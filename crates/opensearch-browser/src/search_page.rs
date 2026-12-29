//! Every internal page: home, results, welcome, vault, library, saved file and the scriptless
//! reader. All of them go through `page`, so they share one stylesheet (`assets/ui/base.css`) and
//! one script (`assets/ui/ui.js`), which documents the `data-send` attributes used here.

use opensearch_ai::AiOverview;
use opensearch_ranker::SearchResponse;

use crate::renderer::{RenderNode, RenderTree};

const STYLE: &str = include_str!("../assets/ui/base.css");
const SCRIPT: &str = include_str!("../assets/ui/ui.js");
const TEXT_FONT: &str = include_str!("../assets/fonts/text.css");
const MONO_FONT: &str = include_str!("../assets/fonts/mono.css");

const NAME: &str = "Open<span>Search</span>";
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
/// input with its button.
pub fn page_shell(title: &str, body: &str) -> String {
    page(title, "", &format!("<main>{body}</main>"))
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
        "set_sec:",
        &level,
        &[
            ("standard", "Standard", "Blocks ads, trackers and pop-up windows."),
            ("safer", "Safer", "Also blocks 3D graphics and audio features that can identify your computer. A few sites look different."),
            ("safest", "Safest", "Also turns scripts off and shows pages as plain text. Many sites will not fully work."),
        ],
    );
    page(
        "Welcome",
        "",
        &format!(
            r#"<main class="setup">
<h1>Set up OpenSearch</h1>
<p>OpenSearch searches the pages and files you add to your library, and the web. Your library stays on this computer. This is beta 0.1, so expect rough edges.</p>
<fieldset><legend>How should pages load?</legend>{routes}</fieldset>
<fieldset><legend>How much should be blocked?</legend>{levels}</fieldset>
<p class="quiet">You can change both at any time from the button at the left of the address bar.</p>
<div class="actions">
<button class="primary" data-send="finish_onboarding">Start browsing</button>
<button data-send="open_vault_onboarding">Create a vault first</button>
</div>
</main>"#
        ),
    )
}

fn choices(name: &str, prefix: &str, current: &str, options: &[(&str, &str, &str)]) -> String {
    let rows: String = options
        .iter()
        .map(|(value, label, effect)| {
            let checked = if *value == current { " checked" } else { "" };
            format!(
                r#"<label><input type="radio" name="{name}" data-send="{prefix}{value}"{checked}><b>{label}</b><span>{effect}</span></label>"#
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
        ("Open", "Your library is written to the vault when you close OpenSearch.")
    } else if vault_exists {
        ("Locked", "Enter your passphrase to load your library.")
    } else {
        ("Not created", "Your library is only in memory now and is lost when you close OpenSearch. A vault keeps it on this computer, encrypted.")
    };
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
        r#"<h2>Erase everything</h2>
<p>Destroys the vault, its key and your library on this computer. This cannot be undone.</p>
<div class="actions"><button class="danger" data-send="vault_wipe" data-ask="Destroy the vault, its key and your library? This cannot be undone.">Erase everything</button></div>"#
    } else {
        ""
    };
    page(
        "Vault",
        "",
        &format!(
            r#"<main>
<h1>Vault</h1>
<p>{intro}</p>
{note}{form}
<dl><dt>Vault</dt><dd>{state}</dd><dt>Library</dt><dd>{saved}</dd><dt>Opens with</dt><dd>{key}</dd></dl>
{erase}
<details><summary>How the vault is encrypted</summary>
<p>Each part of the file is encrypted twice, with XChaCha20-Poly1305 and then AES-256-GCM. The keys come from your passphrase through Argon2id, which makes guessing slow.</p></details>
</main>"#
        ),
    )
}

/// The library (`opensearch://index`): add a website or a folder.
pub fn render_index_html(
    doc_count: usize,
    default_url: &str,
    default_folder: &str,
    status_msg: Option<&str>,
) -> String {
    let saved = if doc_count == 0 {
        "Your library is empty. Pages and files you add here can be searched without the internet.".to_string()
    } else {
        format!(
            "{} you can search without the internet.",
            count(doc_count, "page or file", "pages and files")
        )
    };
    page(
        "Library",
        "",
        &format!(
            r#"<main>
<h1>Library</h1>
<p>{saved}</p>
{note}
<h2>Add a folder</h2>
<form data-send="index_folder:"><label for="folder">Folder on this computer</label>
<div class="row"><input id="folder" value="{folder}" spellcheck="false" required><button class="primary">Add folder</button></div></form>
<p class="quiet">Adds PDF, Word, PowerPoint and Excel files, books, text, web pages, code and the names of pictures, including those in subfolders. Scanned pages have no text to find.</p>
<h2>Add a website</h2>
<form data-send="crawl:"><label for="site">Address of a page</label>
<div class="row"><input id="site" value="{url}" placeholder="example.com/articles" spellcheck="false" required><button class="primary">Add website</button></div></form>
<p class="quiet">Saves that page and pages it links to, up to 15 in total, using this tab’s connection.</p>
</main>"#,
            note = note(status_msg),
            folder = escape_html(default_folder),
            url = escape_html(default_url),
        ),
    )
}

/// The new tab page (`opensearch://home`).
pub fn render_home_html(view: &HomeView) -> String {
    let (route, reach) = match view.route {
        Route::Direct => ("direct", "Searches your library first, then the web over a direct connection."),
        Route::Tor => ("tor", "Searches your library first, then the web through Tor."),
        Route::Vpn => ("vpn", "Searches your library first, then the web through your VPN."),
        Route::Mixnet => ("mixnet", "Searches your library first, then the web through the mixnet."),
        Route::Offline => ("offline", "You are offline. Only your library is searched."),
    };
    let library = if view.saved == 0 {
        r#"<header><h2>Your library is empty</h2></header>
<p>Add a folder of notes or a website, and you can find anything in it from here, even offline.</p>
<div class="actions"><button data-send="open_index">Add to library</button></div>"#
            .to_string()
    } else {
        let pages: String = view
            .recent
            .iter()
            .map(|p| {
                format!(
                    r#"<li><a href="{}" data-nav><span>{}</span><span>{}</span></a></li>"#,
                    escape_html(&p.url),
                    escape_html(&p.title),
                    escape_html(&place(&p.url).0),
                )
            })
            .collect();
        let list = if pages.is_empty() {
            String::new()
        } else {
            format!(r#"<ul class="pages">{pages}</ul>"#)
        };
        format!(
            r#"<header><h2>Library</h2><span class="quiet">{}</span><button class="link" data-send="open_index">Add more</button></header>{list}"#,
            count(view.saved, "page", "pages")
        )
    };
    let vault = match view.vault {
        VaultState::Open => "",
        VaultState::Locked => {
            r#"<p class="note">Your vault is locked, so pages saved in it are not searched. <button class="link" data-send="open_vault">Unlock vault</button></p>"#
        }
        VaultState::Missing if view.saved > 0 => {
            r#"<p class="note">Your library is lost when you close OpenSearch. <button class="link" data-send="open_vault">Create a vault to keep it</button></p>"#
        }
        VaultState::Missing => "",
    };
    page(
        "New tab",
        "",
        &format!(
            r#"<div class="band {route}">
<h1 class="name">{NAME}</h1>
{search}
<p class="reach">{reach}</p>
</div>
<main class="home">
{library}
{vault}
</main>"#,
            search = search_form("", view.words, true),
        ),
    )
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
    let (focus, hint) = if home {
        (" autofocus", " placeholder=\"Search your library and the web\"")
    } else {
        ("", "")
    };
    format!(
        r#"<form class="search" role="search" data-send="search:"><div class="field"><input value="{}" aria-label="Search" autocomplete="off" spellcheck="false"{hint}{combobox}{focus}>{suggestions}</div><button class="primary">Search</button></form>"#,
        escape_html(value)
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
    let (wide, content) = match view.tab {
        "images" => (" wide", images_html(view)),
        "ai" => (
            "",
            excerpts_html(view).unwrap_or_else(|| {
                format!(
                    "<section><h1 class=\"count\">No excerpts for “{}”</h1><p class=\"quiet\">Excerpts are quoted from pages that match your search.</p></section>",
                    escape_html(view.query)
                )
            }),
        ),
        _ => {
            let side = if view.tab == "all" { excerpts_html(view) } else { None };
            ("", format!("{}{}", hits_html(view), side.unwrap_or_default()))
        }
    };
    page(
        view.query,
        "",
        &format!(
            r#"<header class="bar"><div class="top"><button class="name" data-send="home" aria-label="OpenSearch home">{NAME}</button>{search}</div>
<nav aria-label="Kind of result">{filters}</nav></header>
<main class="results{wide}">{content}</main>"#,
            search = search_form(view.query, &[], false),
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
            return r#"<section><p class="count" role="status">Searching the web…</p></section>"#.to_string();
        }
        let advice = if view.tab == "local" {
            r#"<p>Only files you have added are searched here.</p><div class="actions"><button data-send="open_index">Add a folder</button></div>"#
        } else if view.web {
            "<p>Try fewer or different words.</p>"
        } else {
            "<p>Only your library was searched, because web search is off or you are offline.</p>"
        };
        return format!(
            "<section><h1>Nothing found for “{}”</h1>{advice}</section>",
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
                r#"<li><a href="{url}" data-nav>{title}</a><p class="where"><b>{host}</b>{path}</p><p>{snippet}</p></li>"#,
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
        r#"<section><p class="count" role="status">{total}.{waiting}</p><ol class="hits">{items}</ol>{pager}</section>"#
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
    Some(format!(r#"<aside class="quotes"><h2>Quoted from matching pages</h2><ol>{items}</ol></aside>"#))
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

/// A website at the Safest level: its text only, with none of its scripts.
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
            r#"<main class="reader"><p class="source">{}<br>Text only, because protection is set to Safest.</p><h1>{}</h1>{nodes}</main>"#,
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
    let digits = n.to_string();
    let mut grouped = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(d);
    }
    format!("{grouped} {}", if n == 1 { one } else { many })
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
