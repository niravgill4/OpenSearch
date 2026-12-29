//! Every internal page: home, results, welcome, vault, library, saved file and the scriptless
//! reader. All of them go through `page`, so they share one stylesheet (`assets/ui/base.css`) and
//! one script (`assets/ui/ui.js`), which documents the `data-send` attributes used here.

use opensearch_ai::AiOverview;
use opensearch_ranker::SearchResponse;

use crate::menu;
use crate::renderer::{RenderNode, RenderTree};

const STYLE: &str = include_str!("../assets/ui/base.css");
const SCRIPT: &str = include_str!("../assets/ui/ui.js");
const TEXT_FONT: &str = include_str!("../assets/fonts/text.css");
const MONO_FONT: &str = include_str!("../assets/fonts/mono.css");

// Photographs for tiles, each a class of its own. Pages only carry the ones they show.
/// How many of the user's own places the start page offers.
pub(crate) const PLACES: usize = 5;

const STARS: &str = include_str!("../assets/photos/stars.css");
const BEACH: &str = include_str!("../assets/photos/beach.css");
const HILLS: &str = include_str!("../assets/photos/hills.css");
const MIST: &str = include_str!("../assets/photos/mist.css");

const PER_PAGE: usize = 10;

/// An image found by a web search.
#[derive(Debug, Clone)]
pub struct ImageResult {
    pub title: String,
    pub image_url: String,
    pub thumb_url: String,
    pub source_url: String,
    pub domain: String,
}

/// How pages reach the internet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Direct,
    Tor,
    /// The user's own VPN, through its proxy.
    Vpn,
    /// Relays that also hide when something is sent.
    Mixnet,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultState {
    Missing,
    Locked,
    Open,
}

/// A page or file in the library.
#[derive(Debug, Clone)]
pub struct SavedPage {
    pub title: String,
    pub url: String,
}

pub struct HomeView<'a> {
    pub saved: usize,
    /// Words in the library, offered while typing.
    pub words: &'a [String],
    pub route: Route,
    pub vault: VaultState,
    /// The latest saved pages, newest first.
    pub recent: &'a [SavedPage],
    /// Bookmarks and websites opened lately, offered below the search field.
    pub places: &'a [SavedPage],
    /// Requests to ads and trackers stopped since the browser was opened.
    pub stopped: usize,
    /// The hosts stopped most often, with how many times.
    pub most_stopped: &'a [(String, usize)],
    /// The web is searched as well as the library.
    pub web_search: bool,
}

pub struct ResultsView<'a> {
    pub query: &'a str,
    pub response: &'a SearchResponse,
    pub images: &'a [ImageResult],
    pub excerpts: Option<&'a AiOverview>,
    /// `all`, `images`, `local` or `ai`.
    pub tab: &'a str,
    pub saved: usize,
    /// The web has further results that are not loaded yet.
    pub more: bool,
    pub page: usize,
    /// A web search is still running.
    pub searching: bool,
    /// Web search is on and the browser is not offline.
    pub web: bool,
}

/// An internal page. `title` is plain text; `body` is HTML and goes inside `<main>`.
///
/// Plain elements are styled already. Classes for use in `body`: `primary` and `danger` on
/// buttons, `note` on a status message, `actions` around a group of buttons, `row` around an
/// input with its button. The page is one white tile; `<main class="board">` holds several.
///
/// A page that is in the menu has the menu's other pages beside it. In a large window a tile with
/// the page's icon takes the room below a short page, and a photo the room beside it.
pub fn page_shell(title: &str, body: &str) -> String {
    let Some((group, here)) = menu::find(title) else {
        let main = format!(
            r#"<main class="paged alone"><section class="sheet">{body}</section><div class="tile photo mist view"></div></main>"#
        );
        return page(title, MIST, &main);
    };
    let places: String = menu::GROUPS
        .iter()
        .map(|g| {
            let rows: String = g
                .places
                .iter()
                .map(|place| {
                    let current = if std::ptr::eq(place, here) { r#" aria-current="page""# } else { "" };
                    format!(
                        r#"<button data-send="{}"{current}>{}<span>{}</span></button>"#,
                        place.command,
                        ph(place.icon),
                        place.label
                    )
                })
                .collect();
            format!("<h2>{}</h2>{rows}", g.title)
        })
        .collect();
    let (photo, look) = match group.colour {
        "yellow" => (BEACH, "beach"),
        "mint" => (STARS, "stars"),
        "coral" => (MIST, "mist"),
        _ => (HILLS, "hills"),
    };
    let main = format!(
        r#"<main class="paged"><nav class="tile places" aria-label="OpenSearch’s pages">{places}</nav>
<div class="column"><section class="sheet">{body}</section><div class="fill"><div class="tile {}">{}</div></div></div>
<div class="tile photo {look} view"></div></main>"#,
        group.colour,
        ph(here.icon),
    );
    page(title, photo, &main)
}

/// Icons of the Phosphor font in `assets/fonts/text.css`, which holds only the ones used.
mod icon {
    pub const ARROW: &str = "\u{e06c}";
    pub const SEARCH: &str = "\u{e30c}";
    pub const FILE: &str = "\u{e23a}";
    pub const ARTICLE: &str = "\u{e0a8}";
    pub const LOCKED: &str = "\u{e308}";
    pub const UNLOCKED: &str = "\u{e30a}";
    pub const FOLDER: &str = "\u{e25a}";
    pub const GLOBE: &str = "\u{e28e}";
    pub const DOWNLOAD: &str = "\u{e20c}";
    pub const IMPORT: &str = "\u{e010}";
    pub const MICROPHONE: &str = "\u{e326}";
}

/// Ways to fill an empty library.
fn ways_to_add() -> String {
    let rows: String = [
        (icon::FOLDER, "open_index", "A folder on this computer"),
        (icon::GLOBE, "open_index", "A website"),
        (icon::IMPORT, "go:opensearch://import", "Bookmarks from another browser"),
        (icon::DOWNLOAD, "go:opensearch://offline", "Wikipedia and maps, to use offline"),
    ]
    .iter()
    .map(|(icon, command, label)| {
        format!(r#"<li><button data-send="{command}">{}<span>{label}</span></button></li>"#, ph(icon))
    })
    .collect();
    format!(r#"<ul class="ways">{rows}</ul>"#)
}

/// The latest pages of the library. As many are shown as there is room for.
fn saved_list(pages: &[SavedPage]) -> String {
    let rows: String = pages
        .iter()
        .map(|p| {
            let kind = if p.url.starts_with("file://") { icon::FILE } else { icon::ARTICLE };
            format!(
                r#"<li><a href="{url}" title="{url}" data-nav>{}<span>{}</span></a></li>"#,
                ph(kind),
                escape_html(&p.title),
                url = escape_html(&p.url),
            )
        })
        .collect();
    format!("<ul>{rows}</ul>")
}

fn ph(icon: &str) -> String {
    format!(r#"<i class="ph" aria-hidden="true">{icon}</i>"#)
}

fn page(title: &str, extra_style: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width\">\n<title>{}</title>\n\
         <style>{TEXT_FONT}{extra_style}{STYLE}</style>\n</head>\n<body>\n{body}\n\
         <script>{SCRIPT}</script>\n</body>\n</html>",
        escape_html(title)
    )
}

/// What differs from one page to the next.
pub(crate) struct Parts<'a> {
    pub title: String,
    pub style: &'a str,
    pub body: &'a str,
}

/// Takes apart what `page` made, unless the page has a script of its own.
pub(crate) fn parts(html: &str) -> Option<Parts<'_>> {
    let (head, rest) = html.split_once("<title>")?.1.split_once("</title>\n<style>")?;
    let (style, rest) = rest.strip_prefix(TEXT_FONT)?.split_once(STYLE)?;
    let body = rest.strip_prefix("</style>\n</head>\n<body>\n")?.split_once("\n<script>")?;
    let ours = body.1.strip_prefix(SCRIPT)? == "</script>\n</body>\n</html>";
    let title = head.replace("&quot;", "\"").replace("&gt;", ">").replace("&lt;", "<").replace("&amp;", "&");
    (ours && !body.0.contains("<script")).then_some(Parts { title, style, body: body.0 })
}

/// First run (`opensearch://welcome`): choose a connection and a protection level.
pub fn render_welcome_html(tor_default: bool, sec_level: &str, offline_only: bool) -> String {
    let route = if offline_only {
        "offline"
    } else if tor_default {
        "tor"
    } else {
        "direct"
    };
    let routes = choices(
        "route",
        ["photo hills", "photo stars", "photo mist"],
        "set_mode:",
        route,
        &[
            ("direct", "Direct", "Fastest. Your provider can see which sites you visit, and sites see your IP address."),
            ("tor", "Tor", "Slower. Your provider sees only that you use Tor, and sites see a Tor address instead of yours."),
            ("offline", "Offline", "Nothing is sent. You can search and read only what is in your library."),
        ],
    );
    let level = sec_level.to_ascii_lowercase();
    let levels = choices(
        "level",
        ["mint", "yellow", "coral"],
        "set_sec:",
        &level,
        &[
            ("standard", "Standard", "Blocks ads, trackers and pop-up windows."),
            ("safer", "Safer", "Also hides your graphics card and sound system, which can identify your computer. Sites work as usual."),
            ("safest", "Safest", "Also runs scripts a slower way that closes a common route into browsers. Sites work, and heavy ones are slower."),
        ],
    );
    page(
        "Welcome",
        &[HILLS, STARS, MIST].concat(),
        &format!(
            r#"<main class="board setup">
<div class="tile"><div><h1>Set up OpenSearch</h1>
<p>It searches the pages and files you add to your library, and the web. Your library stays on this computer. This is beta 0.1, so expect rough edges.</p></div>
<div class="actions">
<button data-send="open_vault_onboarding">Create a vault first</button>
<button class="primary" data-send="finish_onboarding">Start browsing</button>
</div></div>
<fieldset><legend>How should pages load?</legend>{routes}</fieldset>
<fieldset><legend>How much should be blocked?</legend>{levels}</fieldset>
</main>"#
        ),
    )
}

/// One tile for each option, in the colours of `looks`.
fn choices(name: &str, looks: [&str; 3], prefix: &str, current: &str, options: &[(&str, &str, &str); 3]) -> String {
    let rows: String = options
        .iter()
        .zip(looks)
        .map(|((value, label, effect), look)| {
            let checked = if *value == current { " checked" } else { "" };
            format!(
                r#"<label class="tile {look}"><span class="title">{label}</span><span>{effect}</span><input type="radio" name="{name}" data-send="{prefix}{value}"{checked}></label>"#
            )
        })
        .collect();
    format!(r#"<div class="choices">{rows}</div>"#)
}

/// The encrypted vault (`opensearch://vault`).
pub fn render_vault_html(
    vault_exists: bool,
    unlocked: bool,
    hw_bound: bool,
    doc_count: usize,
    status_msg: Option<&str>,
) -> String {
    let note = note(status_msg);
    let saved = count(doc_count, "page", "pages");
    let key = if hw_bound {
        "Your passphrase, on this computer only"
    } else {
        "Your passphrase"
    };
    let (state, intro) = if unlocked {
        ("Open", "Your library is written to the vault while you work and when you close OpenSearch.")
    } else if vault_exists {
        ("Locked", "Enter your passphrase to load your library.")
    } else {
        ("Not created", "Your library is only in memory now and is lost when you close OpenSearch. A vault keeps it on this computer, encrypted.")
    };
    let lock = ph(if unlocked { icon::UNLOCKED } else { icon::LOCKED }).replace("ph", "ph big");
    let form = if unlocked {
        r#"<div class="actions"><button class="primary" data-send="vault_save">Save library now</button></div>"#.to_string()
    } else {
        let (label, button, auto, warning) = if vault_exists {
            ("Passphrase", "Unlock vault", "current-password", "")
        } else {
            (
                "Choose a passphrase",
                "Create vault",
                "new-password",
                r#"<p class="quiet">There is no way to recover a forgotten passphrase.</p>"#,
            )
        };
        format!(
            r#"<form data-send="vault_submit:" data-exact><label for="pass">{label}</label>
<div class="row"><input id="pass" type="password" autocomplete="{auto}" autofocus required><button type="button" data-show="pass" aria-pressed="false">Show</button><button class="primary">{button}</button></div>{warning}</form>"#
        )
    };
    let erase = if vault_exists || doc_count > 0 {
        r#"<section class="tile coral whole"><h2>Erase everything</h2>
<p>Destroys the vault, its key and your library on this computer. This cannot be undone.</p>
<div class="actions"><button class="danger" data-send="vault_wipe" data-ask="Destroy the vault, its key and your library? This cannot be undone.">Erase everything</button></div></section>"#
    } else {
        ""
    };
    page(
        "Vault",
        MIST,
        &format!(
            r#"<main class="board filled">
<section class="tile lead wide-7">
<h1>Vault</h1>
<p>{intro}</p>
{note}{form}
<details><summary>How the vault is encrypted</summary>
<p>Each part of the file is encrypted twice, with XChaCha20-Poly1305 and then AES-256-GCM. The keys come from your passphrase through Argon2id, which makes guessing slow.</p></details>
</section>
<section class="tile dark state wide-5" aria-label="State of the vault">
{lock}<p>{state}</p>
<dl><dt>Library</dt><dd>{saved}</dd><dt>Opens with</dt><dd>{key}</dd></dl>
</section>
{erase}
<div class="fill whole"><div class="tile photo mist"></div></div>
</main>"#
        ),
    )
}

/// The library (`opensearch://index`): add a website or a folder.
pub fn render_index_html(
    doc_count: usize,
    default_url: &str,
    default_folder: &str,
    recent: &[SavedPage],
    status_msg: Option<&str>,
) -> String {
    let (number, unit) = grouped(doc_count, "page or file", "pages and files");
    page(
        "Library",
        BEACH,
        &format!(
            r#"<main class="board whole-window">
<section class="tile lead wide-8 saved">
<h1>Library</h1>
<p>Everything here can be searched and read without the internet.</p>
{note}
<div class="list">{list}</div>
<p class="number">{number}</p><p>{unit}</p>
</section>
<div class="tile photo beach wide-4"></div>
<section class="tile mint half">
<h2>Add a folder</h2>
<form data-send="index_folder:"><label for="folder">Folder on this computer</label>
<div class="row"><input id="folder" value="{folder}" spellcheck="false" required><button class="primary">Add folder</button></div></form>
<p class="quiet">Adds PDF, Word, PowerPoint and Excel files, books, text, web pages, code and the names of pictures, including those in subfolders. Scanned pages have no text to find.</p>
</section>
<section class="tile yellow half">
<h2>Add a website</h2>
<form data-send="crawl:"><label for="site">Address of a page</label>
<div class="row"><input id="site" value="{url}" placeholder="example.com/articles" spellcheck="false" required><button class="primary">Add website</button></div></form>
<p class="quiet">Saves that page and pages it links to, up to 15 in total, using this tab’s connection.</p>
</section>
</main>"#,
            note = note(status_msg),
            list = if doc_count == 0 { ways_to_add() } else { saved_list(recent) },
            folder = escape_html(default_folder),
            url = escape_html(default_url),
        ),
    )
}

/// The new tab page (`opensearch://home`).
pub fn render_home_html(view: &HomeView) -> String {
    let (photo, look, title, effect, command, action) = match view.route {
        Route::Direct | Route::Vpn | Route::Mixnet => {
            (STARS, "stars", "Go through Tor", "Sites see a Tor address instead of yours.", "new_tab:tor", "New Tor tab")
        }
        Route::Tor => {
            (STARS, "stars", "This tab uses Tor", "Sites see a Tor address instead of yours.", "set_mode:direct", "Use a direct connection")
        }
        Route::Offline => {
            (MIST, "mist", "You are offline", "Nothing is sent, from any tab.", "set_mode:online", "Go online")
        }
    };
    let saved = if view.saved == 0 {
        format!(
            r#"<h2>Your library is empty</h2>
<p>What you add can be found from here, even offline.</p><div class="list">{}</div>
<p class="number">0</p><button class="link" data-send="open_index">pages in your library</button>"#,
            ways_to_add()
        )
    } else {
        let (number, unit) = grouped(view.saved, "page", "pages");
        format!(
            r#"<h2>Recently saved</h2><div class="list">{}</div>
<p class="number">{number}</p><button class="link" data-send="open_index">{unit} in your library</button>"#,
            saved_list(view.recent)
        )
    };
    let (lock, vault, vault_does, vault_action) = match view.vault {
        VaultState::Open => (icon::UNLOCKED, "Vault", "Keeps your library, encrypted.", "Open"),
        VaultState::Locked => (icon::LOCKED, "Vault", "Your library is in it.", "Unlock to search it"),
        VaultState::Missing => (icon::UNLOCKED, "No vault", "Your library is lost when you close OpenSearch.", "Create one"),
    };
    let web = if view.route == Route::Offline {
        r#"<div class="tile mint web"><h2>Web search</h2><p class="end">Not while you are offline.</p></div>"#.to_string()
    } else {
        format!(
            r#"<label class="tile mint web"><span class="title">Web search</span><span class="does">Finds pages outside your library too.</span><input type="checkbox" data-send="web_search"{}><span class="off">Off, library only</span><span class="on">On</span></label>"#,
            if view.web_search { " checked" } else { "" }
        )
    };
    let (stopped, requests) = grouped(view.stopped, "request", "requests");
    let most = view.most_stopped.iter().map(|(_, times)| *times).max().unwrap_or(1).max(1);
    let hosts: String = view
        .most_stopped
        .iter()
        .map(|(host, times)| {
            format!(
                r#"<li style="--part:{:.3}"><span>{}</span><b>{}</b></li>"#,
                *times as f32 / most as f32,
                escape_html(host),
                grouped(*times, "", "").0
            )
        })
        .collect();
    let hosts = if hosts.is_empty() {
        "<p class=\"none\">The ones asked for most by the pages you open are listed here.</p>".to_string()
    } else {
        format!(r#"<div class="hosts"><ol>{hosts}</ol></div>"#)
    };
    page(
        "New tab",
        &[photo, BEACH].concat(),
        &format!(
            r#"<main class="board home">
<section class="tile find"><h1>What are you looking for?</h1>{search}{places}</section>
<section class="tile photo {look} route"><h2>{title}</h2><p>{effect}</p><button class="end" data-send="{command}">{action}</button></section>
<section class="tile yellow saved">{saved}</section>
<section class="tile coral stopped"><h2>Ads and trackers</h2>{hosts}<p class="number end" id="stopped">{stopped}</p><p>{requests} stopped since you opened OpenSearch</p></section>
<button class="tile dark vault" data-send="open_vault"><span class="title">{vault}</span><span class="does">{vault_does}</span>{lock}<span>{vault_action}</span></button>
{web}
<button class="tile photo beach low add" data-send="open_index"><span class="title">Add to your library</span><span class="go">Folders and websites, to search offline {arrow}</span></button>
</main>"#,
            search = search_form("", view.words, true),
            places = places(view),
            lock = ph(lock).replace("ph", "ph big"),
            arrow = ph(icon::ARROW),
        ),
    )
}

/// Where to go without typing: the user's own places, then things to begin with.
fn places(view: &HomeView) -> String {
    let own = view.places.iter().take(PLACES).map(|p| {
        format!(
            r#"<a href="{url}" title="{url}" data-nav>{}<span>{}</span></a>"#,
            ph(icon::GLOBE),
            escape_html(&p.title),
            url = escape_html(&p.url),
        )
    });
    let begin = [
        (icon::IMPORT, "go:opensearch://import", "Import bookmarks"),
        (icon::DOWNLOAD, "go:opensearch://offline", "Save for offline"),
        (icon::MICROPHONE, "go:opensearch://voice", "Speak a command"),
    ]
    .into_iter()
    .map(|(icon, command, label)| format!(r#"<button data-send="{command}">{}<span>{label}</span></button>"#, ph(icon)));
    let begin = begin.take(3_usize.saturating_sub(view.places.len()));
    format!(r#"<div class="quick">{}</div>"#, own.chain(begin).collect::<String>())
}

fn search_form(value: &str, words: &[String], home: bool) -> String {
    let suggestions = if words.is_empty() {
        String::new()
    } else {
        let json = serde_json::to_string(words).unwrap_or_else(|_| "[]".to_string());
        format!(
            r#"<ul id="words" role="listbox" aria-label="Suggestions" data-words="{}" hidden></ul>"#,
            escape_html(&json)
        )
    };
    let combobox = if words.is_empty() {
        ""
    } else {
        r#" role="combobox" aria-expanded="false" aria-controls="words" aria-autocomplete="list""#
    };
    let focus = if home { " autofocus" } else { "" };
    format!(
        r#"<form class="search" role="search" data-send="search:"><div class="field">{}<input value="{}" aria-label="Search" placeholder="Search your library and the web" autocomplete="off" spellcheck="false"{combobox}{focus}><button class="primary" aria-label="Search">{}</button>{suggestions}</div></form>"#,
        ph(icon::SEARCH),
        escape_html(value),
        ph(icon::ARROW),
    )
}

/// Search results (`opensearch://search?q=`).
pub fn render_serp_html(view: &ResultsView) -> String {
    let filters: String = [("all", "Everything"), ("local", "Files"), ("images", "Images"), ("ai", "Excerpts")]
        .iter()
        .map(|(key, label)| {
            let current = if *key == view.tab { r#" aria-current="page""# } else { "" };
            format!(r#"<button data-send="tab:{key}"{current}>{label}</button>"#)
        })
        .collect();
    let found = |inner: String| format!(r#"<section class="tile found wide">{inner}</section>"#);
    let content = match view.tab {
        "images" => found(images_html(view)),
        "ai" => excerpts_html(view).map(|quotes| quotes.replacen("quotes", "quotes whole", 1)).unwrap_or_else(|| {
                found(format!(
                    "<h1>No excerpts for “{}”</h1><p>Excerpts are quoted from pages that match your search.</p>",
                    escape_html(view.query)
                ))
            }),
        _ => {
            let side = if view.tab == "all" { excerpts_html(view) } else { None };
            let wide = if side.is_some() { "" } else { " wide" };
            format!(r#"<section class="tile found{wide}">{}</section>{}"#, hits_html(view), side.unwrap_or_default())
        }
    };
    page(
        view.query,
        BEACH,
        &format!(
            r#"<main class="board filled results">
<header class="tile ask">{search}<nav class="kinds" aria-label="Kind of result">{filters}</nav></header>
{content}
<div class="fill whole"><button class="tile photo beach low" data-send="open_index"><span class="title">Look in more places</span><span class="go">Add a folder or a website to your library {arrow}</span></button></div></main>"#,
            search = search_form(view.query, &[], false),
            arrow = ph(icon::ARROW),
        ),
    )
}

fn hits_html(view: &ResultsView) -> String {
    let hits: Vec<_> = view
        .response
        .results
        .iter()
        .filter(|r| view.tab != "local" || r.url.starts_with("file://"))
        .collect();
    let waiting = if view.searching { " Searching the web…" } else { "" };
    if hits.is_empty() {
        if view.searching {
            let line = "<li><i></i><i></i><i></i></li>";
            return format!(
                r#"<p class="count" role="status">Searching the web…</p><ol class="hits waiting" aria-hidden="true">{}</ol>"#,
                line.repeat(4)
            );
        }
        let advice = if view.tab == "local" {
            r#"<p>Only files you have added are searched here.</p><div class="actions"><button data-send="open_index">Add a folder</button></div>"#
        } else if view.web {
            "<p>Try fewer or different words.</p>"
        } else {
            "<p>Only your library was searched, because web search is off or you are offline.</p>"
        };
        return format!(
            "<h1>Nothing found for “{}”</h1>{advice}",
            escape_html(view.query)
        );
    }

    let loaded_pages = hits.len().div_ceil(PER_PAGE);
    let page = view.page.clamp(1, loaded_pages);
    let items: String = hits
        .iter()
        .skip((page - 1) * PER_PAGE)
        .take(PER_PAGE)
        .map(|hit| {
            let (host, path) = place(&hit.url);
            let path = if path.is_empty() { String::new() } else { format!(" {}", escape_html(&path)) };
            format!(
                r#"<li><p class="where"><b>{host}</b>{path}</p><a href="{url}" data-nav>{title}</a><p>{snippet}</p></li>"#,
                url = escape_html(&hit.url),
                title = escape_html(&hit.title),
                host = escape_html(&host),
                snippet = highlight_query_terms(&hit.snippet, view.query),
            )
        })
        .collect();

    let more = view.more && view.tab == "all";
    let pager = if loaded_pages > 1 || more {
        let back = if page > 1 { r#"<button data-send="prev_page">Previous</button>"# } else { "" };
        let next = if page < loaded_pages || more { r#"<button data-send="next_page">Next</button>"# } else { "" };
        let of = if more { String::new() } else { format!(" of {loaded_pages}") };
        format!(r#"<nav class="pager" aria-label="Pages of results">{back}<span>Page {page}{of}</span>{next}</nav>"#)
    } else {
        String::new()
    };
    let total = if more {
        format!("First {}", count(hits.len(), "result", "results"))
    } else {
        count(hits.len(), "result", "results")
    };
    format!(
        r#"<p class="count" role="status">{total}.{waiting}</p><ol class="hits">{items}</ol>{pager}"#
    )
}

fn images_html(view: &ResultsView) -> String {
    if view.images.is_empty() {
        let text = if view.searching {
            return r#"<p class="count" role="status">Searching for images…</p>"#.to_string();
        } else if view.web {
            "Try fewer or different words."
        } else {
            "Images come from the web, and web search is off or you are offline."
        };
        return format!("<h1>No images for “{}”</h1><p>{text}</p>", escape_html(view.query));
    }
    let items: String = view
        .images
        .iter()
        .map(|img| {
            format!(
                r#"<li><a href="{}" data-nav><img src="{}" loading="lazy" alt=""><span class="title">{}</span><span class="quiet">{}</span></a></li>"#,
                escape_html(&img.source_url),
                escape_html(&img.thumb_url),
                escape_html(&img.title),
                escape_html(&img.domain),
            )
        })
        .collect();
    format!(
        r#"<p class="count" role="status">{}.</p><ul class="images">{items}</ul>"#,
        count(view.images.len(), "image", "images")
    )
}

/// The overview is sentences copied from matching pages, each ending in its source number. It is
/// shown as what it is: quotes, each with the page it came from.
fn excerpts_html(view: &ResultsView) -> Option<String> {
    let overview = view.excerpts.filter(|o| !o.citations.is_empty())?;
    let mut rest = overview.summary.as_str();
    let mut items = String::new();
    for (number, title, url) in &overview.citations {
        let marker = format!("[{number}]");
        let Some(end) = rest.find(&marker) else { break };
        items.push_str(&format!(
            r#"<li><p>{}</p><a href="{}" data-nav>{}</a></li>"#,
            highlight_query_terms(rest[..end].trim(), view.query),
            escape_html(url),
            escape_html(title),
        ));
        rest = &rest[end + marker.len()..];
    }
    Some(format!(r#"<aside class="tile yellow quotes"><h2>Quoted from matching pages</h2><ol>{items}</ol></aside>"#))
}

/// A saved file (`file://`).
pub fn render_local_file_html(url: &str, content: &str) -> String {
    let path = url.strip_prefix("file://").unwrap_or(url);
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    page(
        name,
        MONO_FONT,
        &format!(
            r#"<main class="file"><h1>{}</h1><p class="quiet">{}</p><pre>{}</pre></main>"#,
            escape_html(name),
            escape_html(path),
            escape_html(content),
        ),
    )
}

/// A website at the "Text only" level: its text only, with none of its scripts.
pub fn render_scriptless_page_html(url: &str, tree: &RenderTree) -> String {
    let mut nodes = String::new();
    let mut in_list = false;
    for node in &tree.nodes {
        let is_item = matches!(node, RenderNode::ListItem(_));
        if is_item != in_list {
            nodes.push_str(if is_item { "<ul>" } else { "</ul>" });
            in_list = is_item;
        }
        match node {
            // The page's own first heading usually repeats its title, which is shown above.
            RenderNode::Heading { text, .. } if *text == tree.title => {}
            RenderNode::Heading { level, text } => {
                let level = (*level).clamp(2, 4);
                nodes.push_str(&format!("<h{level}>{}</h{level}>", escape_html(text)));
            }
            RenderNode::Paragraph(p) => nodes.push_str(&format!("<p>{}</p>", escape_html(p))),
            RenderNode::CodeBlock(c) => nodes.push_str(&format!("<pre>{}</pre>", escape_html(c))),
            RenderNode::ListItem(item) => nodes.push_str(&format!("<li>{}</li>", escape_html(item))),
            RenderNode::Link { text, href } => nodes.push_str(&format!(
                r#"<p><a href="{}" data-nav>{}</a></p>"#,
                escape_html(href),
                escape_html(text)
            )),
        }
    }
    if in_list {
        nodes.push_str("</ul>");
    }
    page(
        &tree.title,
        MONO_FONT,
        &format!(
            r#"<main class="reader"><p class="source">{}<br>Text only, because protection is set to Text only.</p><h1>{}</h1>{nodes}</main>"#,
            escape_html(url),
            escape_html(&tree.title),
        ),
    )
}

fn note(message: Option<&str>) -> String {
    message
        .map(|m| format!(r#"<p class="note" role="status">{}</p>"#, escape_html(m)))
        .unwrap_or_default()
}

/// `1 page`, `1,204 pages`.
pub(crate) fn count(n: usize, one: &str, many: &str) -> String {
    let (number, unit) = grouped(n, one, many);
    format!("{number} {unit}")
}

/// A number with its thousands apart, and the word that goes with it.
pub(crate) fn grouped<'a>(n: usize, one: &'a str, many: &'a str) -> (String, &'a str) {
    let digits = n.to_string();
    let mut grouped = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(d);
    }
    (grouped, if n == 1 { one } else { many })
}

/// Where a result lives: its site and path, or the file's name's folder for a file.
fn place(raw: &str) -> (String, String) {
    if let Some(path) = raw.strip_prefix("file://") {
        let folder = path.rfind(['/', '\\']).map(|at| &path[..at]).unwrap_or("");
        return ("File".to_string(), folder.to_string());
    }
    let Ok(url) = url::Url::parse(raw) else {
        return (raw.to_string(), String::new());
    };
    let host = url.host_str().unwrap_or("").trim_start_matches("www.").to_string();
    let path = url.path().trim_matches('/').split('/').filter(|p| !p.is_empty()).collect::<Vec<_>>();
    (host, path.join(" / "))
}

/// Collapses arbitrary whitespace and removes orphan spaces before punctuation.
pub fn normalize_snippet(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .replace(" ,", ",")
        .replace(" .", ".")
        .replace(" !", "!")
        .replace(" ?", "?")
        .replace(" :", ":")
        .replace(" ;", ";")
}

/// Marks words in `snippet` that start with a query word, and escapes the rest.
fn highlight_query_terms(snippet: &str, query: &str) -> String {
    let clean = normalize_snippet(&snippet.replace("<b>", "").replace("</b>", ""));
    let text: Vec<char> = clean.chars().collect();
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let terms: Vec<Vec<char>> = query
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| !c.is_alphanumeric()).chars().map(fold).collect())
        .filter(|t: &Vec<char>| t.len() >= 3)
        .collect();

    let mut out = String::with_capacity(clean.len() + 32);
    let mut plain = String::new();
    let mut at = 0;
    while at < text.len() {
        let word_start = at == 0 || !text[at - 1].is_alphanumeric();
        let found = terms
            .iter()
            .filter(|_| word_start)
            .filter(|t| text[at..].len() >= t.len() && t.iter().zip(&text[at..]).all(|(a, b)| *a == fold(*b)))
            .map(Vec::len)
            .max();
        if let Some(len) = found {
            out.push_str(&escape_html(&plain));
            plain.clear();
            let word: String = text[at..at + len].iter().collect();
            out.push_str(&format!("<mark>{}</mark>", escape_html(&word)));
            at += len;
        } else {
            plain.push(text[at]);
            at += 1;
        }
    }
    out.push_str(&escape_html(&plain));
    out
}

pub fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
