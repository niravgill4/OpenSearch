//! Windows whose engine itself hides what sets a computer apart.
//!
//! WebView2 offers no way to change what a page can measure below JavaScript, and scripts that
//! patch the answers can be noticed. Firefox's engine has this built in, made for the Tor
//! Browser: every window claims the same time zone, screen, processor, fonts and graphics card.
//! So this uses the Firefox that is installed, unchanged, with a profile of its own that is
//! thrown away. The only thing Firefox still does by itself is ask Mozilla for its lists of
//! revoked certificates and the like and for a new version, which goes the same way. It is
//! separate from the rest of the browser on purpose, because it is an engine of its own.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// The Firefox on this computer.
pub fn find() -> Option<PathBuf> {
    let mut places: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("OPENSEARCH_FIREFOX") {
        places.push(path.into());
    }
    if cfg!(windows) {
        for folder in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            let Some(folder) = std::env::var_os(folder) else { continue };
            for name in ["Mozilla Firefox", "Firefox ESR"] {
                places.push(Path::new(&folder).join(name).join("firefox.exe"));
            }
        }
    } else {
        for folder in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
            places.extend(["firefox", "firefox-esr"].map(|name| folder.join(name)));
        }
    }
    places.into_iter().find(|path| path.is_file())
}

/// Everything that belongs to a window, which ends together. On Windows, Firefox starts itself
/// again and gives way to that copy, so ending only the first would leave the window open.
#[cfg(windows)]
struct Together(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Together {
    fn new(first: &Child) -> io::Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::*;
        unsafe {
            let job = Self(CreateJobObjectW(std::ptr::null(), std::ptr::null()));
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = std::mem::size_of_val(&limits) as u32;
            let limited = !job.0.is_null()
                && SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) != 0
                && AssignProcessToJobObject(job.0, first.as_raw_handle()) != 0;
            if limited { Ok(job) } else { Err(io::Error::last_os_error()) }
        }
    }
}

#[cfg(windows)]
impl Drop for Together {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
        }
    }
}

/// How a window reaches the internet.
pub struct Connection {
    /// The port of a SOCKS5 proxy on this computer. Everything goes through it, names included.
    pub proxy_port: u16,
    /// Refuse pages that are not encrypted.
    pub https_only: bool,
}

/// A window, closed and forgotten when dropped.
pub struct MaskedWindow {
    firefox: Child,
    #[cfg(windows)]
    together: Option<Together>,
    profile: PathBuf,
}

impl MaskedWindow {
    /// Opens `url` with a new profile in `profile`, a folder that does not exist yet.
    pub fn open(firefox: &Path, profile: PathBuf, connection: &Connection, url: &str) -> io::Result<Self> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a web address"));
        }
        std::fs::create_dir(&profile)?;
        std::fs::write(profile.join("user.js"), preferences(connection))?;
        let started = Command::new(firefox)
            // The first process on Windows would otherwise end at once.
            .args(if cfg!(windows) { &["--wait-for-browser"][..] } else { &[] })
            .args(["--no-remote", "--new-instance", "--profile"])
            .arg(&profile)
            .arg(url)
            // A proxy or log set for other programs must not apply.
            .env_remove("MOZ_LOG")
            .env("MOZ_CRASHREPORTER_DISABLE", "1")
            .env("MOZ_DATA_REPORTING", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match started {
            Ok(firefox) => {
                let window = Self {
                    #[cfg(windows)]
                    together: Together::new(&firefox).ok(),
                    firefox,
                    profile,
                };
                // Without it the window could outlive this program and its proxy.
                #[cfg(windows)]
                if window.together.is_none() {
                    return Err(io::Error::other("Windows did not allow it"));
                }
                Ok(window)
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&profile);
                Err(e)
            }
        }
    }

    /// Whether the user has not closed it yet.
    pub fn is_open(&mut self) -> bool {
        matches!(self.firefox.try_wait(), Ok(None))
    }
}

impl Drop for MaskedWindow {
    fn drop(&mut self) {
        #[cfg(windows)]
        self.together.take();
        let _ = self.firefox.kill();
        let _ = self.firefox.wait();
        // Firefox's other processes take a moment to let go of its files.
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.profile).is_ok() || !self.profile.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

const PREFERENCES: &[(&str, &str)] = &[
    // The masking itself. Changing any one of these for one user would set that user apart.
    ("privacy.resistFingerprinting", "true"),
    ("privacy.resistFingerprinting.pbmode", "true"),
    ("privacy.resistFingerprinting.letterboxing", "true"),
    ("privacy.resistFingerprinting.block_mozAddonManager", "true"),
    ("privacy.spoof_english", "2"),
    ("intl.accept_languages", "\"en-US, en\""),
    ("browser.display.use_system_colors", "false"),
    ("privacy.window.maxInnerWidth", "1400"),
    ("privacy.window.maxInnerHeight", "900"),
    ("webgl.enable-debug-renderer-info", "false"),
    ("media.peerconnection.enabled", "false"),
    // Nothing is kept, and websites are kept apart.
    ("browser.privatebrowsing.autostart", "true"),
    ("network.cookie.cookieBehavior", "5"),
    ("privacy.trackingprotection.enabled", "true"),
    ("privacy.globalprivacycontrol.enabled", "true"),
    ("signon.rememberSignons", "false"),
    ("browser.formfill.enable", "false"),
    ("browser.sessionstore.resume_from_crash", "false"),
    ("toolkit.winRegisterApplicationRestart", "false"),
    // Only one way out.
    ("network.proxy.type", "1"),
    ("network.proxy.socks", "\"127.0.0.1\""),
    ("network.proxy.socks_version", "5"),
    ("network.proxy.socks_remote_dns", "true"),
    ("network.proxy.socks5_remote_dns", "true"),
    ("network.proxy.no_proxies_on", "\"\""),
    ("network.proxy.allow_hijacking_localhost", "true"),
    ("network.proxy.failover_direct", "false"),
    ("network.trr.mode", "5"),
    ("network.http.http3.enable", "false"),
    ("network.webtransport.enabled", "false"),
    ("network.file.disable_unc_paths", "true"),
    ("network.gio.supported-protocols", "\"\""),
    // Nothing is fetched before it is asked for.
    ("network.dns.disablePrefetch", "true"),
    ("network.dns.disablePrefetchFromHTTPS", "true"),
    ("network.prefetch-next", "false"),
    ("network.predictor.enabled", "false"),
    ("network.http.speculative-parallel-limit", "0"),
    ("browser.places.speculativeConnect.enabled", "false"),
    ("browser.urlbar.speculativeConnect.enabled", "false"),
    ("browser.search.suggest.enabled", "false"),
    ("browser.urlbar.suggest.searches", "false"),
    ("browser.urlbar.quicksuggest.enabled", "false"),
    ("browser.search.update", "false"),
    // Firefox's own conversations.
    ("datareporting.policy.dataSubmissionEnabled", "false"),
    ("datareporting.healthreport.uploadEnabled", "false"),
    ("datareporting.usage.uploadEnabled", "false"),
    ("toolkit.telemetry.enabled", "false"),
    ("toolkit.telemetry.unified", "false"),
    ("toolkit.telemetry.server", "\"\""),
    ("app.normandy.enabled", "false"),
    ("app.shield.optoutstudies.enabled", "false"),
    // Without this, Firefox would copy the update settings of this profile to the user's own Firefox.
    ("app.update.auto.migrated", "true"),
    ("app.update.checkInstallTime", "false"),
    ("browser.shell.checkDefaultBrowser", "false"),
    ("browser.discovery.enabled", "false"),
    ("browser.ping-centre.telemetry", "false"),
    ("browser.region.update.enabled", "false"),
    ("browser.region.network.url", "\"\""),
    ("browser.safebrowsing.downloads.remote.enabled", "false"),
    ("browser.safebrowsing.malware.enabled", "false"),
    ("browser.safebrowsing.phishing.enabled", "false"),
    ("browser.safebrowsing.blockedURIs.enabled", "false"),
    ("browser.safebrowsing.provider.google4.updateURL", "\"\""),
    ("browser.safebrowsing.provider.google5.updateURL", "\"\""),
    ("browser.safebrowsing.provider.google.updateURL", "\"\""),
    ("browser.safebrowsing.provider.mozilla.updateURL", "\"\""),
    ("network.captive-portal-service.enabled", "false"),
    ("captivedetect.canonicalURL", "\"\""),
    ("network.connectivity-service.enabled", "false"),
    ("dom.push.connection.enabled", "false"),
    ("dom.push.serverURL", "\"\""),
    ("extensions.update.enabled", "false"),
    ("extensions.systemAddon.update.enabled", "false"),
    ("extensions.systemAddon.update.url", "\"\""),
    ("extensions.getAddons.cache.enabled", "false"),
    ("extensions.getAddons.showPane", "false"),
    ("extensions.pocket.enabled", "false"),
    ("media.gmp-manager.url", "\"\""),
    ("media.gmp-manager.updateEnabled", "false"),
    ("media.gmp-provider.enabled", "false"),
    ("media.gmp-gmpopenh264.enabled", "false"),
    ("media.gmp-widevinecdm.enabled", "false"),
    ("media.eme.enabled", "false"),
    ("identity.fxaccounts.enabled", "false"),
    ("browser.ml.enable", "false"),
    ("browser.translations.enable", "false"),
    ("services.settings.poll_interval", "2147483647"),
    // Pages about Firefox instead of the one that was asked for.
    ("browser.aboutwelcome.enabled", "false"),
    ("browser.preonboarding.enabled", "false"),
    ("termsofuse.bypassNotification", "true"),
    ("trailhead.firstrun.didSeeAboutWelcome", "true"),
    ("datareporting.policy.firstRunURL", "\"\""),
    ("startup.homepage_welcome_url", "\"\""),
    ("startup.homepage_override_url", "\"\""),
    ("browser.startup.homepage_override.mstone", "\"ignore\""),
    ("browser.startup.page", "0"),
    ("browser.startup.homepage", "\"about:blank\""),
    ("browser.newtabpage.enabled", "false"),
    ("browser.newtabpage.activity-stream.feeds.system.topsites", "false"),
    ("browser.newtabpage.activity-stream.feeds.topsites", "false"),
    ("browser.newtabpage.activity-stream.discoverystream.enabled", "false"),
    ("browser.newtabpage.activity-stream.showSponsored", "false"),
    ("browser.newtabpage.activity-stream.showSponsoredTopSites", "false"),
    ("browser.newtabpage.activity-stream.unifiedAds.tiles.enabled", "false"),
    ("browser.newtabpage.activity-stream.unifiedAds.spocs.enabled", "false"),
    ("browser.newtabpage.activity-stream.unifiedAds.adsFeed.enabled", "false"),
    ("browser.newtabpage.activity-stream.unifiedAds.endpoint", "\"\""),
    ("browser.topsites.contile.enabled", "false"),
    ("browser.newtabpage.activity-stream.feeds.telemetry", "false"),
    ("browser.newtabpage.activity-stream.feeds.section.topstories", "false"),
    // It must not put itself in the start menu or the taskbar, or suggest things.
    ("browser.privateWindowSeparation.enabled", "false"),
    ("browser.privacySegmentation.createdShortcut", "true"),
    ("browser.newtabpage.activity-stream.asrouter.providers.onboarding", r#""{\"id\":\"onboarding\",\"enabled\":false}""#),
    ("browser.newtabpage.activity-stream.asrouter.providers.cfr", r#""{\"id\":\"cfr\",\"enabled\":false}""#),
    ("browser.newtabpage.activity-stream.asrouter.providers.message-groups", r#""{\"id\":\"message-groups\",\"enabled\":false}""#),
    ("browser.newtabpage.activity-stream.asrouter.providers.messaging-experiments", r#""{\"id\":\"messaging-experiments\",\"enabled\":false}""#),
    ("browser.newtabpage.activity-stream.asrouter.userprefs.cfr.addons", "false"),
    ("browser.newtabpage.activity-stream.asrouter.userprefs.cfr.features", "false"),
];

fn preferences(connection: &Connection) -> String {
    let line = |name: &str, value: &str| format!("user_pref(\"{name}\", {value});\n");
    let mut out: String = PREFERENCES.iter().map(|(name, value)| line(name, value)).collect();
    // Firefox looks for a new version of itself some time after its last look, which was now.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    out += &line("app.update.lastUpdateTime.background-update-timer", &now.to_string());
    out += &line("network.proxy.socks_port", &connection.proxy_port.to_string());
    out += &line("dom.security.https_only_mode", &connection.https_only.to_string());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_pages_are_opened_and_nothing_stays() {
        let folder = std::env::temp_dir().join(format!("opensearch_gecko_{}", std::process::id()));
        let connection = Connection { proxy_port: 1, https_only: true };
        let open = |program: &str, url: &str| MaskedWindow::open(Path::new(program), folder.clone(), &connection, url);
        assert!(open("firefox", "--headless").is_err() && open("firefox", "file:///etc/passwd").is_err());
        assert!(open("/no/such/program", "https://example.com/").is_err());
        assert!(!folder.exists());
    }

    #[test]
    fn every_preference_is_set_once() {
        let names: std::collections::HashSet<_> = PREFERENCES.iter().map(|(name, _)| name).collect();
        assert_eq!(names.len(), PREFERENCES.len());
    }
}
