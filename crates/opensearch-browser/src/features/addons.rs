//! Add-ons: small programs in a sandbox that can restyle pages, add notes and reorder results.
//! Each is kept as the zip it came in, named after its own checksum, so that one that has been
//! altered on the disk no longer runs.

use std::path::Path;
use std::sync::Arc;

use opensearch_assist::addons::{Addon, AddonError, PageInput, SearchItem};
use sha2::{Digest, Sha256};

use super::clean_path;
use crate::app::OpenSearchApp;
use crate::pages::addons;
use crate::webviews::Pane;

/// An add-on that has been added, with the checksum of its file.
pub(crate) struct Installed {
    pub id: String,
    pub addon: Addon,
}

/// Every add-on in `folder` whose file is still what was added.
pub(crate) fn load(folder: &Path) -> Vec<Arc<Installed>> {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut found: Vec<Arc<Installed>> = files
        .filter_map(|file| {
            let id = file.file_name().to_str()?.strip_suffix(".zip")?.to_string();
            let bytes = std::fs::read(file.path()).ok()?;
            let addon = (checksum(&bytes) == id).then(|| Addon::from_zip(&bytes).ok())??;
            Some(Arc::new(Installed { id, addon }))
        })
        .collect();
    found.sort_by(|a, b| a.addon.manifest.name.cmp(&b.addon.manifest.name));
    found
}

fn checksum(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Checks the add-on at `file` and copies it into `folder`.
fn install(file: &Path, folder: &Path) -> Result<Installed, String> {
    if file.metadata().map_err(|_| AddonError::Unreadable.to_string())?.len() > 64 * 1024 * 1024 {
        return Err(AddonError::TooLarge.to_string());
    }
    let bytes = std::fs::read(file).map_err(|_| AddonError::Unreadable.to_string())?;
    let addon = Addon::from_zip(&bytes).map_err(|e| e.to_string())?;
    let id = checksum(&bytes);
    std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::write(folder.join(format!("{id}.zip")), &bytes))
        .map_err(|e| format!("The add-on could not be saved: {e}"))?;
    Ok(Installed { id, addon })
}

impl OpenSearchApp {
    pub(super) fn addons_command(&mut self, name: &str, value: &str) -> bool {
        let tab = self.tab().id;
        match name {
            "addon_add" => match install(&clean_path(value), &self.paths.addons()) {
                Ok(new) => {
                    let name = new.addon.manifest.name.clone();
                    self.addons = load(&self.paths.addons());
                    self.tell(tab, format!("Added {name}. Read what it may do, then turn it on."));
                }
                Err(e) => self.tell(tab, e),
            },
            "addon_on" => {
                let (id, on) = value.split_once(':').unwrap_or((value, "off"));
                self.settings.addons.retain(|a| a != id);
                if on == "on" {
                    self.settings.addons.push(id.to_string());
                }
                self.save_settings();
                self.redraw_own_pages();
            }
            "addon_remove" => {
                if let Some(addon) = self.addons.iter().find(|a| a.id == value).cloned() {
                    self.settings.addons.retain(|a| a != value);
                    self.save_settings();
                    let gone = std::fs::remove_file(self.paths.addons().join(format!("{}.zip", addon.id)));
                    self.addons = load(&self.paths.addons());
                    self.tell(tab, match gone {
                        Ok(()) => format!("Removed {}.", addon.addon.manifest.name),
                        Err(e) => format!("It is off, but its file could not be deleted: {e}"),
                    });
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn addons_page(&self, name: &str) -> Option<String> {
        (name == "addons").then(|| addons::addons(&self.addons, &self.settings.addons, self.tab().notice.as_deref()))
    }

    fn running_addons(&self) -> Vec<Arc<Installed>> {
        self.addons.iter().filter(|a| self.settings.addons.contains(&a.id)).cloned().collect()
    }

    /// Runs the add-ons that are on and meant for this website.
    pub(super) fn run_addons(&mut self, id: u64, address: &str, text: &str) {
        let mut addons = self.running_addons();
        addons.retain(|a| a.addon.manifest.matches_site(address));
        let Some(visit) = self.tab_by_id(id).map(|t| t.visit).filter(|_| !addons.is_empty()) else {
            return;
        };
        let input = PageInput { url: address.to_string(), page_text: text.to_string(), search_results: Vec::new() };
        self.spawn_blocking(move || {
            let (mut styles, mut notes) = (String::new(), Vec::new());
            for installed in &addons {
                let manifest = &installed.addon.manifest;
                match installed.addon.run(&manifest.permissions, &input) {
                    Ok(output) => {
                        styles.push_str(&output.style.unwrap_or_default());
                        notes.extend(output.notes.iter().map(|n| format!("{}: {n}", manifest.name)));
                    }
                    Err(e) => notes.push(format!("{} failed: {e}", manifest.name)),
                }
            }
            Box::new(move |app| {
                if app.tab_by_id(id).is_none_or(|t| t.visit != visit) {
                    return;
                }
                if !styles.is_empty() {
                    app.add_style(id, &styles);
                }
                if !notes.is_empty() {
                    app.status = notes.join("  ");
                }
            })
        });
    }

    /// Lets add-ons change the order of a search's results. They cannot hide any.
    pub(crate) fn rank_with_addons(&mut self, id: u64) {
        let addons = self.running_addons();
        let Some(search) = self.tab_by_id(id).and_then(|t| t.search.as_ref()).filter(|_| !addons.is_empty()) else {
            return;
        };
        let results = &search.response.results;
        let input = PageInput {
            search_results: results
                .iter()
                .map(|r| SearchItem { title: r.title.clone(), url: r.url.clone(), snippet: r.snippet.clone() })
                .collect(),
            ..PageInput::default()
        };
        self.spawn_blocking(move || {
            let mut order: Vec<String> = input.search_results.iter().map(|r| r.url.clone()).collect();
            let before = order.clone();
            for installed in &addons {
                let output = installed.addon.run(&installed.addon.manifest.permissions, &input);
                if let Some(rerank) = output.ok().and_then(|o| o.rerank) {
                    order = rerank.iter().filter_map(|at| before.get(*at).cloned()).collect();
                }
            }
            Box::new(move |app| {
                let Some(tab) = app.tab_by_id(id).filter(|_| order != before) else {
                    return;
                };
                if let Some(search) = &mut tab.search {
                    let place = |url: &str| order.iter().position(|o| o == url).unwrap_or(usize::MAX);
                    search.response.results.sort_by_key(|r| place(&r.url));
                    tab.needs_redraw = true;
                }
            })
        });
    }

    /// Adds a style sheet to the website in `tab`.
    pub(crate) fn add_style(&mut self, tab: u64, css: &str) {
        if let (false, Some(webview)) = (css.is_empty(), self.webviews.get(tab, Pane::Web)) {
            let css = serde_json::Value::from(css);
            let _ = webview.evaluate_script(&format!(
                "(() => {{ const s = new CSSStyleSheet(); s.replaceSync({css}); document.adoptedStyleSheets = [...document.adoptedStyleSheets, s]; }})()"
            ));
        }
    }
}
