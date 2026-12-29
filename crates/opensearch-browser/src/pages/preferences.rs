//! Settings, and choices for one website.

use opensearch_guard::adblock::ListSource;
use opensearch_guard::rules::{Permission, RankAction, Setting};
use opensearch_guard::Route;

use super::{button, field_form, input, not_kept, note, small_button, switch, when};
use crate::features::{source_address, SOURCES};
use crate::search_page::{escape_html, page_shell};
use crate::settings::Settings;

pub struct SettingsView<'a> {
    pub settings: &'a Settings,
    pub lists: &'a [ListSource],
    /// The last website looked at.
    pub site: &'a str,
    pub now: u64,
    pub notice: Option<&'a str>,
}

/// A choice that is sent as `command:value` when changed.
fn choice(command: &str, label: &str, options: &[(&str, &str)], chosen: &str) -> String {
    let options: String = options
        .iter()
        .map(|(value, words)| {
            let selected = if *value == chosen { " selected" } else { "" };
            format!(r#"<option value="{value}"{selected}>{words}</option>"#)
        })
        .collect();
    format!(r#"<label for="{command}">{label}</label><select id="{command}" data-send="{command}">{options}</select>"#)
}

pub fn settings(view: &SettingsView) -> String {
    let settings = view.settings;
    let sources: String = SOURCES
        .iter()
        .map(|(name, provider)| {
            switch(&format!("source:{name}"), settings.web_sources.contains(provider), provider.name())
        })
        .collect();
    let added: String = settings
        .web_sources
        .iter()
        .filter_map(source_address)
        .map(|address| format!("<li>{} {}</li>", escape_html(address), small_button(&format!("source_remove:{address}"), "Remove")))
        .collect();
    let lists: String = view
        .lists
        .iter()
        .map(|l| {
            let age = if l.last_updated == 0 { "never downloaded".to_string() } else { when(view.now, l.last_updated) };
            format!("<li>{}, {age}</li>", escape_html(&l.name))
        })
        .collect();
    page_shell(
        "Settings",
        &format!(
            r#"<h1>Settings</h1>{note}
<h2>Connection</h2>
{tor}{strict}
<form data-send-all="vpn_proxy:">{vpn}<div class="actions"><button>Save</button></div></form>
<p class="quiet">Most VPN programs offer a SOCKS5 proxy. With its address here you can send single tabs or websites through the VPN. If the proxy stops, those pages stop too.</p>
<h2>Protection</h2>
{level}{letterbox}
<p>Ads and trackers are blocked from lists. The ones built in are short, so download the full ones.</p><ul>{lists}</ul>
<div class="actions">{update}</div>
<h2>Searching</h2>
{device}{web}
<p>Ask these on the web:</p>{sources}<ul>{added}</ul>
{source_form}
<h2>Memory</h2>{remember}
<h2>Help</h2><p>A model that runs on this computer can answer from your library, explain and translate pages, and carry out small tasks.</p><div class="actions">{model}</div>
<h2>For one website</h2><p>Choose its connection, its place in results, whether ads are blocked and what it may use.</p>
{site_form}
<h2>More</h2><div class="actions">{recovery}{travel}{sync}{aliases}{downloads}</div>"#,
            note = note(view.notice),
            tor = switch("tor_default", settings.tor_for_new_tabs, "Open new tabs in Tor"),
            strict = switch("strict_sites", settings.strict_sites, "Keep every website fully apart, even when one links to another (some sign-ins stop working)"),
            vpn = input("vpn_proxy", "Your VPN’s proxy", &settings.vpn_proxy, "127.0.0.1:1080"),
            level = choice("set_sec", "Level", &[("standard", "Standard: websites work normally"), ("safer", "Safer: also hides your graphics card and sound system"), ("safest", "Safest: also runs scripts a slower, safer way"), ("text", "Text only: no scripts, and many websites do not work")], &settings.security),
            letterbox = switch("letterbox", settings.letterbox, "Hide the exact size of the window from websites"),
            update = button("ads_update", "Download the full lists"),
            device = switch("device_first", settings.device_first, "Skip the web when this computer has enough results"),
            web = switch("web_search", settings.web_search, "Search the web as well as this computer"),
            source_form = field_form("source_add", "Add another", "", "https://searx.example or https://example.com/search?q=%s", "Add"),
            remember = switch("remember_pages", settings.remember_pages, "Remember the words of pages I read, so that I can search them"),
            site_form = field_form("site_settings", "Website", view.site, "example.com", "Choose"),
            model = button("model_look", "Choose a local model"),
            recovery = button("go:opensearch://recovery", "Recovery code"),
            travel = button("go:opensearch://travel", "Travel"),
            sync = button("go:opensearch://sync", "Keep devices in step"),
            aliases = button("go:opensearch://aliases", "Email aliases"),
            downloads = button("go:opensearch://downloads", "Downloads"),
        ),
    )
}

pub struct SiteView<'a> {
    pub site: &'a str,
    pub route: Option<Route>,
    pub rank: Option<RankAction>,
    pub ads: bool,
    pub remember: &'a str,
    pub permissions: Vec<(Permission, Setting)>,
    pub vpn: bool,
    pub mixnet: bool,
    pub kept: bool,
    pub notice: Option<&'a str>,
}

pub fn site(view: &SiteView) -> String {
    let mut routes = vec![("usual", "Whatever the tab uses"), ("tor", "Always Tor")];
    if view.vpn {
        routes.push(("vpn", "Always my VPN"));
    }
    if view.mixnet {
        routes.push(("mixnet", "Always the mixnet"));
    }
    let route = match view.route {
        Some(Route::Tor) => "tor",
        Some(Route::Vpn) => "vpn",
        Some(Route::Mixnet) => "mixnet",
        _ => "usual",
    };
    let rank = match view.rank {
        Some(RankAction::Pin) => "pin",
        Some(RankAction::Boost) => "boost",
        Some(RankAction::Lower) => "lower",
        Some(RankAction::Block) => "block",
        None => "usual",
    };
    let permissions: String = view
        .permissions
        .iter()
        .map(|(permission, setting)| {
            let chosen = match setting {
                Setting::Allow => "allow",
                Setting::Block => "block",
                _ => "ask",
            };
            choice(&format!("site_permission:{permission:?}"), &format!("{permission:?}"), &[("ask", "Ask me"), ("allow", "Allow"), ("block", "Never")], chosen)
        })
        .collect();
    page_shell(
        view.site,
        &format!(
            r#"<h1>{site}</h1>{note}{kept}{route}{rank}{ads}{remember}<h2>What it may use</h2>{permissions}"#,
            site = escape_html(view.site),
            note = note(view.notice),
            kept = not_kept(view.kept),
            route = choice("site_route", "Connection", &routes, route),
            rank = choice("site_rank", "Place in search results", &[("usual", "As usual"), ("pin", "Always first"), ("boost", "Higher"), ("lower", "Lower"), ("block", "Never show")], rank),
            ads = switch("site_ads", view.ads, "Block ads here"),
            remember = choice("site_remember", "Pages I read here", &[("usual", "As usual"), ("always", "Always remember"), ("never", "Never remember")], view.remember),
        ),
    )
}
