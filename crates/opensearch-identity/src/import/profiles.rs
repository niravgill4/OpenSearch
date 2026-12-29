use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Browser {
    Chrome,
    Edge,
    Brave,
    Vivaldi,
    Firefox,
}

/// One profile of an installed browser, with the files that can be imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserProfile {
    pub browser: Browser,
    pub name: String,
    pub path: PathBuf,
    pub bookmarks: Option<PathBuf>,
    pub history: Option<PathBuf>,
}

/// Where each browser keeps its profiles, relative to a home folder
/// (Windows, then Linux, then macOS).
const ROOTS: &[(Browser, &str)] = &[
    (Browser::Chrome, "AppData/Local/Google/Chrome/User Data"),
    (Browser::Chrome, ".config/google-chrome"),
    (Browser::Chrome, "Library/Application Support/Google/Chrome"),
    (Browser::Edge, "AppData/Local/Microsoft/Edge/User Data"),
    (Browser::Edge, ".config/microsoft-edge"),
    (Browser::Edge, "Library/Application Support/Microsoft Edge"),
    (
        Browser::Brave,
        "AppData/Local/BraveSoftware/Brave-Browser/User Data",
    ),
    (Browser::Brave, ".config/BraveSoftware/Brave-Browser"),
    (
        Browser::Brave,
        "Library/Application Support/BraveSoftware/Brave-Browser",
    ),
    (Browser::Vivaldi, "AppData/Local/Vivaldi/User Data"),
    (Browser::Vivaldi, ".config/vivaldi"),
    (Browser::Vivaldi, "Library/Application Support/Vivaldi"),
    (Browser::Firefox, "AppData/Roaming/Mozilla/Firefox/Profiles"),
    (Browser::Firefox, ".mozilla/firefox"),
    (Browser::Firefox, ".config/mozilla/firefox"),
    (Browser::Firefox, "snap/firefox/common/.mozilla/firefox"),
    (
        Browser::Firefox,
        ".var/app/org.mozilla.firefox/.mozilla/firefox",
    ),
    (
        Browser::Firefox,
        "Library/Application Support/Firefox/Profiles",
    ),
];

pub fn find_profiles(home_dirs: &[PathBuf]) -> Vec<BrowserProfile> {
    let mut found = Vec::new();
    for home in home_dirs {
        for (browser, root) in ROOTS {
            let Ok(entries) = std::fs::read_dir(home.join(root)) else {
                continue;
            };
            let mut dirs: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
            dirs.sort();
            found.extend(dirs.iter().filter_map(|dir| profile(*browser, dir)));
        }
    }
    found
}

fn profile(browser: Browser, dir: &Path) -> Option<BrowserProfile> {
    let name = dir.file_name()?.to_string_lossy().into_owned();
    if matches!(name.as_str(), "System Profile" | "Guest Profile") {
        return None;
    }
    let file = |file: &str| Some(dir.join(file)).filter(|path| path.is_file());
    let (bookmarks, history) = match browser {
        Browser::Firefox => (file("places.sqlite"), file("places.sqlite")),
        _ => (file("Bookmarks"), file("History")),
    };
    (bookmarks.is_some() || history.is_some()).then(|| BrowserProfile {
        browser,
        name,
        path: dir.to_path_buf(),
        bookmarks,
        history,
    })
}
