//! The application driven by its commands, without a window.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use sha2::Digest;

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
    app.command("set_mode:mixnet");
    assert!(app.client(Route::Mixnet, "test").is_err());
    app.command("go:http://plain.example/a");
    assert_eq!(app.tab().url(), "https://plain.example/a");
    app.command("open_insecure:http://plain.example/a");
    assert_eq!(app.tab().url(), "http://plain.example/a");
    app.command("go:https://www.google-analytics.com/");
    assert_eq!(app.tab().url(), "http://plain.example/a", "a tracker must not be opened");
}

#[test]
fn every_page_of_the_browser_exists_and_its_buttons_do_something() {
    let home = Home::new("pages");
    let mut app = home.start();
    let names = [
        "memory", "bookmarks", "projects", "offline", "passwords", "aliases", "receipt", "leaks", "import",
        "personas", "nearby", "settings", "sync", "recovery", "travel", "downloads", "site?site=example.com",
        "ask", "compare", "model", "assistant", "addons", "voice", "age", "mixnet", "masked",
    ];
    for name in names {
        app.open(&format!("opensearch://{name}"));
        let page = app.page_html();
        assert!(!page.contains("There is no such page"), "{name}");
        assert_ne!(app.tab().title(), "Home", "{name} has no title");
        let body = page.split("<main").nth(1).unwrap().split("</main>").next().unwrap();
        for command in body.split("data-send=\"").skip(1).map(|rest| rest.split('"').next().unwrap()) {
            let command = command.split(':').next().unwrap();
            assert!(KNOWN.contains(&command) || FEATURES.contains(&format!("\"{command}\"")), "{name}: {command}");
        }
    }
}

const FEATURES: &str = concat!(
    include_str!("features/accounts.rs"),
    include_str!("features/addons.rs"),
    include_str!("features/age.rs"),
    include_str!("features/masked.rs"),
    include_str!("features/mixnet.rs"),
    include_str!("features/assistant.rs"),
    include_str!("features/help.rs"),
    include_str!("features/bring.rs"),
    include_str!("features/checks.rs"),
    include_str!("features/devices.rs"),
    include_str!("features/maps.rs"),
    include_str!("features/mod.rs"),
    include_str!("features/offline.rs"),
    include_str!("features/organise.rs"),
    include_str!("features/passkeys.rs"),
    include_str!("features/preferences.rs"),
    include_str!("features/proof.rs"),
    include_str!("features/reading.rs"),
    include_str!("features/voice.rs"),
);

/// Commands `app.rs` handles itself.
const KNOWN: [&str; 15] = [
    "go", "open_vault", "back", "home", "remember_pages", "tor_default", "strict_sites", "set_sec", "letterbox",
    "device_first", "web_search", "open_index", "vault_wipe", "search", "nav",
];

#[test]
fn spoken_commands_are_done() {
    let home = Home::new("voice");
    let mut app = home.start();
    let tabs = app.tabs.len();
    app.heard("Open a new tab, please.");
    assert_eq!(app.tabs.len(), tabs + 1);
    app.heard("open example dot com");
    assert_eq!(app.tab().url(), "https://example.com/");
    app.heard("go back");
    assert!(!app.tab().is_website());
    app.heard("the tide is high");
    assert!(app.status.contains("not a command"));
    app.heard("close tab");
    assert_eq!(app.tabs.len(), tabs);
}

#[test]
fn a_passkey_is_kept_in_the_vault_and_offered_only_where_it_belongs() {
    let home = Home::new("passkeys");
    let mut app = home.start();
    app.command("vault_submit:a long enough passphrase");
    until(&mut app, "the vault", |app| app.vault.is_some());
    app.open("https://example.com/");
    let id = app.tab().id;
    let new = r#"{"kind":"create","number":1,"challenge":"AAEC","userId":"dXNlcg","userName":"dana","verification":"required"}"#;
    app.passkey_asked(id, "https://evil.example/", &new.replace(r#""number""#, r#""rpId":"example.com","number""#));
    assert!(app.passkey_prompt().is_none(), "another site's name");
    app.passkey_asked(id, "https://example.com/", new);
    assert!(app.passkey_prompt().unwrap().text.contains("dana at example.com"));
    // Windows Hello would ask on Windows, and nobody is there to answer.
    if cfg!(windows) {
        return;
    }
    app.command("passkey_save");
    assert!(app.passkey_prompt().is_none());
    assert_eq!(app.private.passkeys.passkeys.len(), 1);

    let sign_in = r#"{"kind":"get","number":2,"challenge":"AAAA","quiet":true}"#;
    app.passkey_asked(id, "https://other.example/", sign_in);
    assert!(app.passkey_prompt().is_none(), "a site that has none");
    app.passkey_asked(id, "https://example.com/", sign_in);
    let choice = app.passkey_prompt().unwrap().choices.remove(0);
    assert_eq!(choice.0, "Sign in as dana");
    app.command("passkey_use:AAAA");
    assert_eq!(app.private.passkeys.passkeys[0].last_used, 0, "an unknown passkey");
    app.passkey_asked(id, "https://example.com/", sign_in);
    app.command(&choice.1);
    assert!(app.private.passkeys.passkeys[0].last_used > 0 && app.passkey_prompt().is_none());

    // Leaving the page takes its question away.
    app.passkey_asked(id, "https://example.com/", sign_in);
    app.open("https://other.example/");
    app.tick(&egui::Context::default());
    assert!(app.passkey_asks.is_empty());
}

#[test]
fn a_bookmark_a_project_and_a_rule_for_a_website_are_kept() {
    let home = Home::new("organise");
    let mut app = home.start();
    app.open("https://a.example/page");
    app.command("bookmark");
    assert!(app.private.is_bookmarked("https://a.example/page"));
    app.command("bookmark");
    assert!(!app.private.is_bookmarked("https://a.example/page"));

    app.command("project_new:Trip");
    app.command(r#"project_add:{"name":"Trip","url":"https://a.example/","title":"A"}"#);
    app.command(r#"project_notes:{"name":"Trip","notes":"Pack <warm> things"}"#);
    let page = app.page_html();
    assert!(page.contains("Pack &lt;warm&gt; things") && page.contains("https://a.example/"));

    app.command("site_settings:https://shop.example/basket");
    app.command("site_route:tor");
    app.open("https://www.shop.example/");
    assert_eq!(app.tab().route, Route::Tor, "a website set to Tor must not open directly");
    app.open("https://a.example/");
    assert_eq!(app.tab().route, Route::Tor, "a tab must not leave Tor by itself");
}

#[test]
fn a_travel_copy_brings_the_vault_back() {
    let home = Home::new("travel");
    let mut app = home.start();
    app.command("vault_submit:correct horse");
    until(&mut app, "the vault", |app| app.vault.is_some() && !app.vault_busy);
    app.private.bookmarks.add(opensearch_identity::bookmarks::Bookmark {
        url: "https://a.example/".into(),
        ..Default::default()
    }).unwrap();
    app.changed();
    app.command(r#"travel_leave:{"passphrase":"a very long passphrase"}"#);
    assert!(!app.paths.vault.exists() && app.vault.is_none());
    let page = app.page_html();
    let file = page.split("<code>").nth(1).unwrap().split("</code>").next().unwrap().to_string();
    assert!(std::path::Path::new(&file).exists());

    app.command(&format!(r#"travel_return:{}"#, serde_json::json!({"file": file, "passphrase": "wrong"})));
    assert!(!app.paths.vault.exists());
    app.command(&format!(r#"travel_return:{}"#, serde_json::json!({"file": file, "passphrase": "a very long passphrase"})));
    app.command("vault_submit:correct horse");
    until(&mut app, "the vault", |app| app.vault.is_some() && !app.vault_busy);
    assert!(app.private.is_bookmarked("https://a.example/"));
    std::fs::remove_file(file).unwrap();
}

#[test]
fn a_recovery_code_opens_the_vault_without_the_passphrase() {
    let home = Home::new("recovery");
    let mut app = home.start();
    app.command("vault_submit:correct horse");
    until(&mut app, "the vault", |app| app.vault.is_some() && !app.vault_busy);
    app.open("opensearch://recovery");
    app.command(r#"recovery_make:{"passphrase":"correct horse","kind":"shares"}"#);
    until(&mut app, "the codes", |app| app.page_html().contains("<code>"));
    let page = app.page_html();
    let codes: Vec<&str> = page.split("<code>").skip(1).map(|c| c.split("</code>").next().unwrap()).collect();
    assert_eq!(codes.len(), 3);
    app.lock_vault();
    // As on another computer, where the vault's own key is missing.
    std::fs::remove_file(&app.paths.device_key).unwrap();
    app.device_secret = None;
    app.command(&format!("recovery_use:{}", serde_json::json!({"codes": codes[0]})));
    assert!(!app.vault_busy);
    app.command(&format!("recovery_use:{}", serde_json::json!({"codes": format!("{}\n{}", codes[2], codes[0])})));
    until(&mut app, "the vault", |app| app.vault.is_some() && !app.vault_busy);
    assert!(app.vault.is_some(), "{}", app.status);
}

#[test]
fn an_add_on_is_off_until_allowed_and_does_not_run_once_altered() {
    let home = Home::new("addons");
    let mut app = home.start();
    let wasm = wat::parse_str(r#"(module (memory (export "memory") 1) (func (export "run")))"#).unwrap();
    let digest: String = sha2::Sha256::digest(&wasm).iter().map(|b| format!("{b:02x}")).collect();
    let manifest = format!(
        r#"{{"id":"plain-tides","name":"Plain tides","version":"1.0","permissions":["page_text"],"sites":["harbour.example"],"module":"a.wasm","sha256":"{digest}"}}"#
    );
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in [("addon.json", manifest.as_bytes()), ("a.wasm", wasm.as_slice())] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut zip, bytes).unwrap();
    }
    let file = app.paths.vault.with_file_name("tides.zip");
    std::fs::write(&file, zip.finish().unwrap().into_inner()).unwrap();

    app.open("opensearch://addons");
    app.command(&format!("addon_add:{}", file.display()));
    assert!(app.page_html().contains("Plain tides"), "{:?}", app.tab().notice);
    assert!(app.settings.addons.is_empty());
    let id = app.addons[0].id.clone();
    app.command(&format!("addon_on:{id}:on"));
    assert_eq!(app.settings.addons, [id.clone()]);

    let kept = app.paths.addons().join(format!("{id}.zip"));
    let mut bytes = std::fs::read(&kept).unwrap();
    bytes.push(0);
    std::fs::write(&kept, bytes).unwrap();
    drop(app);
    let mut app = home.start();
    assert!(app.addons.is_empty());
    std::fs::copy(&file, &kept).unwrap();
    app.command(&format!("addon_add:{}", file.display()));
    app.command(&format!("addon_remove:{id}"));
    assert!(app.addons.is_empty() && app.settings.addons.is_empty() && !kept.exists());
}

#[test]
fn a_proof_of_age_is_never_sent_without_asking() {
    let home = Home::new("age");
    let mut app = home.start();
    app.command("vault_submit:a long enough passphrase");
    until(&mut app, "the vault", |app| app.vault.is_some());
    app.open("https://shop.example/wine");
    let id = app.tab().id;
    let query = r#"{"credentials":[{"id":"a","format":"mso_mdoc","meta":{"doctype_value":"eu.europa.ec.av.1"},"claims":[{"path":["eu.europa.ec.av.1","CLAIM"]}]}]}"#;
    let ask = |claim: &str| {
        let query: String = url::form_urlencoded::byte_serialize(query.replace("CLAIM", claim).as_bytes()).collect();
        format!("av://?response_type=vp_token&response_mode=direct_post&client_id=redirect_uri%3Ahttps%3A%2F%2Fcheck.example%2Fa&response_uri=https%3A%2F%2Fcheck.example%2Fa&nonce=n&dcql_query={query}")
    };
    app.age_link(id, &ask("birth_date"));
    assert!(app.age_prompt().is_none() && app.status.contains("more than your age"), "{}", app.status);
    app.age_link(id, &ask("age_over_18"));
    let prompt = app.age_prompt().unwrap();
    assert!(prompt.text.starts_with("shop.example wants proof that you are at least 18. The proof goes to check.example."));
    assert_eq!(prompt.choices[0].0, "Get proofs");
    app.command("age_send");
    assert!(app.age_prompt().is_some(), "there is nothing to send");
    app.open("https://other.example/");
    app.tick(&egui::Context::default());
    assert!(app.age_asks.is_empty());

    app.command(r#"age_offer:openid-credential-offer://?credential_offer={"credential_issuer":"https://id.example","credential_configuration_ids":["proof_of_age"],"grants":{"urn:ietf:params:oauth:grant-type:pre-authorized_code":{"pre-authorized_code":"x","tx_code":{}}}}"#);
    let page = app.feature_page("age").unwrap();
    assert!(page.contains("id.example offers proofs") && page.contains("Code from the issuer"));
}

#[test]
fn only_text_only_keeps_websites_out_of_a_webview() {
    let home = Home::new("levels");
    let mut app = home.start();
    app.open("https://a.example/");
    let visit = app.tab().visit;
    app.command("set_sec:safest");
    assert_eq!(app.tab().visit, visit, "the page may go on");
    app.command("set_sec:text");
    assert!(app.tab().visit > visit, "the page is fetched without its scripts");
    let visit = app.tab().visit;
    app.command("set_sec:safest");
    assert!(app.tab().visit > visit && app.tab().html.is_none());
}
