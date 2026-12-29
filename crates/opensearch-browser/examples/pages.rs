//! Writes every internal page to HTML files, with sample content, to look at in any browser:
//! `cargo run -p opensearch-browser --example pages -- <folder>`

use std::{env, fs, path::PathBuf};

use opensearch_ai::AiOverview;
use opensearch_browser::pages;
use opensearch_browser::search_page::*;
use opensearch_browser::RenderTree;
use opensearch_identity::age::{AgeStore, Offer};
use opensearch_ranker::{SearchResponse, SearchResult};

fn main() -> std::io::Result<()> {
    let out = PathBuf::from(env::args().nth(1).unwrap_or_else(|| "pages".to_string()));
    fs::create_dir_all(&out)?;
    let write = |name: &str, html: String| {
        // Outside the browser there is nobody to send commands to, so show them instead.
        let html = html.replacen("<head>", "<head><script>window.osSend=m=>console.log(m)</script>", 1);
        fs::write(out.join(format!("{name}.html")), html)
    };

    let words: Vec<String> = ["ferry", "fermentation", "field", "fern", "tide"].map(String::from).to_vec();
    let recent: Vec<SavedPage> = [
        ("Tide tables and how they are made", "https://en.wikipedia.org/wiki/Tide_table"),
        ("harbour-interviews.md", "file:///home/sam/notes/harbour-interviews.md"),
        ("Tide-predicting machine", "https://en.wikipedia.org/wiki/Tide-predicting_machine"),
        ("A very long page title that keeps going well past the space there is for it in the list of saved pages", "https://archive.example.org/collections/maritime/1911/reports/annual"),
        ("ferry-timetable-1974.txt", "file:///home/sam/notes/scans/ferry-timetable-1974.txt"),
    ]
    .map(|(t, u)| SavedPage { title: t.into(), url: u.into() })
    .to_vec();
    let recent_places: Vec<SavedPage> = ["Harbour office", "en.wikipedia.org", "sailing.example.org", "Ferry times and prices for the whole year", "commons.wikimedia.org"]
        .map(|t| SavedPage { title: t.into(), url: "https://example.com/".into() })
        .to_vec();
    let most_stopped = [("doubleclick.net", 512), ("google-analytics.com", 344), ("scorecardresearch.com", 120), ("adnxs.com", 77), ("criteo.com", 12)]
        .map(|(h, n)| (h.to_string(), n));
    let home = |saved, route, vault, recent| render_home_html(&HomeView { saved, words: &words, route, vault, recent, places: if saved > 5 { &recent_places } else { &[] }, stopped: if saved == 0 { 0 } else { 1318 }, most_stopped: if saved == 0 { &[] } else { &most_stopped }, web_search: saved != 5 });
    write("home", home(1204, Route::Direct, VaultState::Open, &recent))?;
    write("home-empty", home(0, Route::Direct, VaultState::Missing, &[]))?;
    write("home-offline", home(5, Route::Offline, VaultState::Missing, &recent))?;
    write("home-mixnet", home(5, Route::Mixnet, VaultState::Open, &recent))?;
    write("home-tor", home(5, Route::Tor, VaultState::Locked, &recent))?;

    let hit = |title: &str, url: &str, snippet: &str| SearchResult {
        doc_id: 0,
        url: url.into(),
        title: title.into(),
        snippet: snippet.into(),
        score: 1.0,
    };
    let mut results = vec![
        hit("Tide table", "https://en.wikipedia.org/wiki/Tide_table", "Tide tables are used for tidal prediction and show the daily times and levels of high and low tides, usually for a particular location."),
        hit("harbour-interviews.md", "file:///home/sam/notes/harbour-interviews.md", "He kept the tide table pinned inside the wheelhouse door and wrote the ferry times over it in pencil."),
        hit("Tide-predicting machine", "https://en.wikipedia.org/wiki/Tide-predicting_machine", "A tide-predicting machine was a special-purpose mechanical analog computer, constructed to predict the ebb and flow of sea tides."),
        hit("How to read a tide table: a guide for people who have never needed one before", "https://www.sailing.example.org/guides/beginners/how-to-read-a-tide-table", "Find your port, then the date. Heights are given in metres above chart datum, so add them to the depth on your chart."),
    ];
    for n in 5..=23 {
        results.push(hit(&format!("Harbour record {n}"), &format!("https://archive.example.org/harbour/{n}"), "Daily tide heights as noted by the harbour office."));
    }
    let response = SearchResponse { total_hits: results.len(), elapsed_micros: 1200, results };
    let none = SearchResponse { total_hits: 0, elapsed_micros: 900, results: Vec::new() };
    let excerpts = AiOverview {
        summary: "Tide tables show the daily times and levels of high and low tides, usually for a particular location. [1] He kept the tide table pinned inside the wheelhouse door. [2]".into(),
        citations: vec![
            (1, "Tide table".into(), "https://en.wikipedia.org/wiki/Tide_table".into()),
            (2, "harbour-interviews.md".into(), "file:///home/sam/notes/harbour-interviews.md".into()),
        ],
    };
    let picture = |fill: &str| format!("data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 4 3'><path fill='{fill}' d='M0 0h4v3H0z'/></svg>");
    let images: Vec<ImageResult> = ["%2398a", "%23687", "%23bca", "%23456", "%23cb9", "%23789"]
        .iter()
        .enumerate()
        .map(|(n, fill)| ImageResult {
            title: format!("Harbour photograph {}", n + 1),
            image_url: String::new(),
            thumb_url: picture(fill),
            source_url: "https://commons.wikimedia.org/".into(),
            domain: "commons.wikimedia.org".into(),
        })
        .collect();
    let results_page = |response, tab, searching, web, page| {
        render_serp_html(&ResultsView {
            query: "tide table",
            response,
            images: &images,
            excerpts: Some(&excerpts),
            tab,
            saved: 1204,
            more: true,
            page,
            searching,
            web,
        })
    };
    write("results", results_page(&response, "all", false, true, 1))?;
    write("results-page-3", results_page(&response, "all", true, true, 3))?;
    write("results-files", results_page(&response, "local", false, true, 1))?;
    write("results-images", results_page(&response, "images", false, true, 1))?;
    write("results-none", results_page(&none, "local", false, false, 1))?;

    write("welcome", render_welcome_html(false, "Safer", false))?;
    write("vault-new", render_vault_html(false, false, true, 12, None))?;
    write("vault-locked", render_vault_html(true, false, true, 0, Some("That passphrase did not open the vault.")))?;
    write("vault-open", render_vault_html(true, true, true, 1204, Some("Vault unlocked.")))?;
    write("library", render_index_html(1204, "", "/home/sam/notes", &recent, Some("Added 12 files.")))?;
    write("file", render_local_file_html("file:///home/sam/notes/harbour-interviews.md", "# Harbour interviews\n\nHe kept the tide table pinned inside the wheelhouse door\nand wrote the ferry times over it in pencil.\n"))?;
    write("reader", render_scriptless_page_html(
        "https://en.wikipedia.org/wiki/Tide_table",
        &RenderTree::from_html("https://en.wikipedia.org/wiki/Tide_table", "<title>Tide table</title><body><h1>Tide table</h1><p>Tide tables, sometimes called tide charts, are used for tidal prediction and show the daily times and levels of high and low tides, usually for a particular location.</p><h2>Publication and scope</h2><p>Tide tables are published in various forms, such as paper-based tables and tables available on the Internet.</p><ul><li>Standard ports</li><li>Secondary ports</li></ul><a href='https://en.wikipedia.org/wiki/Tide'>Tide</a><pre>high 04:12  5.1 m</pre></body>"),
    ))?;
    let offer = Offer::from_json(r#"{"credential_issuer":"https://id.example","credential_configuration_ids":["proof_of_age"],"grants":{"urn:ietf:params:oauth:grant-type:pre-authorized_code":{"pre-authorized_code":"x","tx_code":{}}}}"#).ok();
    write("library-empty", render_index_html(0, "", "", &[], None))?;
    write("bookmarks", pages::organise::bookmarks(&[], "", None))?;
    write("projects", pages::organise::projects(&[], None))?;
    write("leaks", pages::checks::leaks(&[], None))?;
    write("passwords", pages::accounts::needs_vault("Passwords", "keeps your passwords"))?;
    write("voice", pages::voice::voice(None))?;
    write("age", pages::age::age(None, true, &AgeStore::default(), offer.as_ref(), 0))?;
    write("mixnet", pages::mixnet::mixnet(Some("The list of relays could not be fetched."), None))?;
    write("shell", page_shell(
        "Page shell",
        "<h1>Page shell</h1><p>Every plain element a page can use.</p><p class=\"note\">A status message.</p><h2>Facts</h2><dl><dt>Connection</dt><dd>Direct</dd><dt>Blocked</dt><dd>14 requests</dd></dl><h2>Table</h2><table><thead><tr><th>Site</th><th>Requests</th></tr></thead><tbody><tr><td>example.org</td><td>12</td></tr></tbody></table><form><label for=\"n\">Name</label><input id=\"n\" placeholder=\"Harbour project\"><fieldset><legend>Options</legend><label><input type=\"checkbox\" checked> Keep a copy of every page</label><label><input type=\"radio\" name=\"r\"> Ask each time</label></fieldset><div class=\"actions\"><button class=\"primary\">Save</button><button>Cancel</button><button class=\"danger\">Delete</button></div></form><details><summary>More</summary><p>Hidden text with <code>code</code>.</p></details>",
    ))?;
    Ok(())
}
