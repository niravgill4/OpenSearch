//! The application driven by its commands, without a window.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::app::OpenSearchApp;
use crate::paths::Paths;
use crate::tabs::{Route, HOME};

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("os_app_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("notes")).unwrap();
        std::fs::write(folder.join("notes/tides.md"), "High water at Dover is at four in the morning.").unwrap();
        std::fs::write(folder.join("notes/bread.txt"), "Bread needs flour, water, salt and yeast.").unwrap();
        Self(folder)
    }

    fn start(&self) -> OpenSearchApp {
        let mut app = OpenSearchApp::with_paths(Paths::in_folder(&self.0));
        // Tests must not reach the internet.
        app.command("web_search:off");
        app
    }

    fn vault(&self) -> PathBuf {
        Paths::in_folder(&self.0).vault
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs frames until `done`, as the window would.
fn until(app: &mut OpenSearchApp, what: &str, done: impl Fn(&OpenSearchApp) -> bool) {
    let ctx = egui::Context::default();
    let started = Instant::now();
    while !done(app) {
        assert!(started.elapsed() < Duration::from_secs(60), "waited too long for {what}: {}", app.status);
        app.tick(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    app.tick(&ctx);
}

fn found(app: &mut OpenSearchApp, words: &str) -> Vec<String> {
    app.command(&format!("search:{words}"));
    let search = app.tab().search.as_ref().unwrap();
    search.response.results.iter().map(|r| r.title.clone()).collect()
}

fn add_notes(app: &mut OpenSearchApp, home: &Home) {
    app.command(&format!("index_folder:{}", home.0.join("notes").display()));
    until(app, "the folder", |app| app.saved == 2);
}

#[test]
fn a_library_is_kept_in_the_vault_and_a_wrong_passphrase_changes_nothing() {
    let home = Home::new("vault");
    let mut app = home.start();
    add_notes(&mut app, &home);
    app.command("vault_submit:short");
    assert!(!home.vault().exists());
    app.command("vault_submit: correct horse ");
    until(&mut app, "the vault", |app| app.vault.is_some() && !app.vault_busy);
    drop(app);

    let before = std::fs::read(home.vault()).unwrap();
    assert!(!before.windows(5).any(|w| w == b"Dover"), "the vault must be encrypted");
    let mut app = home.start();
    assert!(found(&mut app, "dover").is_empty());
    app.command("vault_submit:correct horse");
    until(&mut app, "the refusal", |app| !app.vault_busy);
    assert!(app.vault.is_none());
    drop(app);
    assert_eq!(std::fs::read(home.vault()).unwrap(), before);

    let mut app = home.start();
    app.command("vault_submit: correct horse ");
    until(&mut app, "the vault", |app| app.vault.is_some());
    assert_eq!(app.saved, 2);
    assert_eq!(found(&mut app, "dover"), ["tides.md"]);
}

#[test]
fn closing_while_the_vault_is_still_being_made_loses_nothing() {
    let home = Home::new("closing");
    let mut app = home.start();
    add_notes(&mut app, &home);
    app.command("vault_submit:correct horse");
    drop(app);
    let mut app = home.start();
    app.command("vault_submit:correct horse");
    until(&mut app, "the vault", |app| app.vault.is_some());
    assert_eq!(app.saved, 2);
}

#[test]
fn erasing_leaves_no_files_and_no_library() {
    let home = Home::new("erase");
    let mut app = home.start();
    add_notes(&mut app, &home);
    app.command("vault_submit:correct horse");
    until(&mut app, "the vault", |app| app.vault.is_some() && !app.vault_busy);
    let key = std::fs::read(Paths::in_folder(&home.0).device_key).unwrap();
    app.command("vault_wipe");
    assert_eq!(app.wipe_result.as_deref(), Some(&[][..]));
    assert!(!home.vault().exists());
    assert_ne!(std::fs::read(Paths::in_folder(&home.0).device_key).unwrap(), key);
    assert!(app.vault.is_none());
    assert!(found(&mut app, "dover").is_empty());
    drop(app);
    assert!(!home.vault().exists());
}

#[test]
fn each_tab_keeps_its_own_search_and_place() {
    let home = Home::new("tabs");
    let mut app = home.start();
    add_notes(&mut app, &home);
    assert_eq!(found(&mut app, "dover"), ["tides.md"]);
    let first = app.tab().id;
    app.command("new_tab");
    assert_eq!(app.tab().url(), HOME);
    assert_eq!(found(&mut app, "yeast"), ["bread.txt"]);
    app.command(&format!("switch_tab:{first}"));
    assert_eq!(app.tab().search.as_ref().unwrap().query, "dover");
    app.command("home");
    app.command("back");
    assert_eq!(app.tab().search.as_ref().unwrap().response.results.len(), 1);
    app.command(&format!("close_tab:{first}"));
    assert_eq!(app.tab().search.as_ref().unwrap().query, "yeast");
    let last = app.tab().id;
    app.command(&format!("close_tab:{last}"));
    assert_eq!((app.tabs.len(), app.tab().url()), (1, HOME));
}

#[test]
fn offline_opens_nothing_and_changing_route_reopens_the_page() {
    let home = Home::new("routes");
    let mut app = home.start();
    app.command("set_mode:offline");
    app.command("go:example.com");
    assert_eq!(app.tab().url(), "opensearch://welcome");
    assert!(app.tab().error.is_some());
    app.command("home");
    app.command("set_mode:direct");
    app.command("go:example.com");
    assert_eq!(app.tab().url(), "https://example.com/");
    let visit = app.tab().visit;
    app.command("set_mode:vpn");
    assert_eq!(app.tab().route, Route::Vpn);
    assert!(app.tab().visit > visit && app.tab().needs_load);
    // A route that is not set up must fail rather than go another way.
    assert!(app.client(Route::Vpn, "test").is_err());
    app.command("go:http://plain.example/a");
    assert_eq!(app.tab().url(), "https://plain.example/a");
    app.command("open_insecure:http://plain.example/a");
    assert_eq!(app.tab().url(), "http://plain.example/a");
    app.command("go:https://www.google-analytics.com/");
    assert_eq!(app.tab().url(), "http://plain.example/a", "a tracker must not be opened");
}
