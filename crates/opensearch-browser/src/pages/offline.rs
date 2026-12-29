//! Saved websites, trips, archives and topic packs.

use opensearch_docs::offline::{OfflinePage, OfflineSite};
use opensearch_docs::packs::VerifiedPack;
use opensearch_docs::zim::ZimRef;

use super::maps::{map_size, saved_maps};
use super::{button, date, field_form, file_form, input, link, not_kept, note, small_button, when};
use crate::features::own_address;
use crate::private_data::SavedMap;
use crate::search_page::{count, escape_html, page_shell};

/// What an archive shows: an article, or titles that match a search.
pub enum ArchiveView {
    Article { title: String, heading: String, html: String },
    Found { title: String, hits: Vec<ZimRef> },
}

pub fn offline(
    sites: &[OfflineSite],
    maps: &[SavedMap],
    archives: &[(String, String)],
    current: &str,
    kept: bool,
    now: u64,
    notice: Option<&str>,
) -> String {
    let saved: String = sites
        .iter()
        .enumerate()
        .map(|(n, site)| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                link(&own_address("saved", &[("site", &n.to_string())]), &site.title),
                count(site.pages.len(), "page", "pages"),
                when(now, site.saved_at),
                small_button(&format!("offline_delete:{n}"), "Delete"),
            )
        })
        .collect();
    let saved = if saved.is_empty() {
        "<p>Nothing is saved yet.</p>".to_string()
    } else {
        format!("<table><thead><tr><th>Title</th><th>Size</th><th>Saved</th><th></th></tr></thead><tbody>{saved}</tbody></table>")
    };
    let archives: String = archives
        .iter()
        .enumerate()
        .map(|(n, (file, title))| {
            format!(
                "<li>{} {}</li>",
                link(&own_address("archive", &[("file", file)]), title),
                small_button(&format!("archive_remove:{n}"), "Remove from this list")
            )
        })
        .collect();
    page_shell(
        "Saved for offline",
        &format!(
            r#"<h1>Saved for offline</h1>{note}{kept}{saved}
<h2>Save a website</h2>
{site_form}
<p class="quiet">Saves the text of up to 60 pages, starting there and following its links. Pictures and video are not saved.</p>
<h2>Pack for a trip</h2>
{trip_form}
<p class="quiet">Searches the web and saves the ten best pages it can read, so you have them without a connection.</p>
<h2>Maps</h2>
{maps}
{map_form}
<p class="quiet">Streets, paths and places from OpenStreetMap, encrypted on this computer and opened by your vault. OpenSearch knows where 7,342 towns are without asking anyone. The map itself comes from build.protomaps.com, which can tell which area was downloaded; use Tor if that matters.</p>
<h2>Wikipedia and other archives</h2>
<ul>{archives}</ul>
<p>Download an archive that ends in .zim from {kiwix}, then add it here. It is read from where it is, so keep the file.</p>
{archive_form}
<h2>Topic packs</h2>
<p>A topic pack is a file of pages someone put together. You can look inside before you add it, and make your own from a {projects}.</p>
{pack_form}"#,
            note = note(notice),
            kept = not_kept(kept),
            site_form = field_form("offline_save", "Its address", current, "example.com/guide", "Save"),
            trip_form = format!(
                r#"<form data-send-all="trip:">{}{}<div class="actions"><button>Pack</button></div></form>"#,
                input("topic", "Where, or what about", "", "Lisbon with children"),
                map_size("map", "A map of the place", true),
            ),
            maps = saved_maps(maps, now),
            map_form = format!(
                r#"<form data-send-all="map_save:">{}{}<div class="actions"><button>Save the map</button></div></form>"#,
                input("place", "Town or position", "", "Porto, or 41.15, -8.61"),
                map_size("size", "How much", false),
            ),
            kiwix = link("https://library.kiwix.org/", "Kiwix"),
            archive_form = file_form("archive_add", "The archive’s location", "Add"),
            projects = link("opensearch://projects", "project"),
            pack_form = file_form("pack_open", "The pack’s location", "Look inside"),
        ),
    )
}

pub fn saved_site(number: usize, site: &OfflineSite, now: u64) -> String {
    let pages: String = site
        .pages
        .iter()
        .map(|p| {
            let address = own_address("saved", &[("site", &number.to_string()), ("page", &p.url)]);
            format!("<li>{}</li>", link(&address, &p.title))
        })
        .collect();
    page_shell(
        &site.title,
        &format!("<h1>{}</h1><p class=\"quiet\">Saved {}</p><ul>{pages}</ul>", escape_html(&site.title), when(now, site.saved_at)),
    )
}

/// `html` has been cleaned by the document crate.
pub fn saved_page(number: usize, site: &OfflineSite, page: &OfflinePage, html: &str) -> String {
    let all = own_address("saved", &[("site", &number.to_string())]);
    page_shell(
        &page.title,
        &format!(
            r#"<p class="quiet">Saved {} from {}. {}</p><h1>{}</h1><div data-nav-all>{html}</div>"#,
            date(site.saved_at),
            link(&page.url, &page.url),
            link(&all, "All pages"),
            escape_html(&page.title),
        ),
    )
}

pub fn archive(file: &str, find: &str, view: &ArchiveView) -> String {
    let (title, body) = match view {
        ArchiveView::Article { title, heading, html } => {
            (title, format!("<h1>{}</h1><div data-nav-all>{html}</div>", escape_html(heading)))
        }
        ArchiveView::Found { title, hits } => {
            let rows: String = hits
                .iter()
                .map(|hit| format!("<li>{}</li>", link(&own_address("archive", &[("file", file), ("path", &hit.path)]), &hit.title)))
                .collect();
            let rows = if rows.is_empty() { "<p>No article has a title that starts with this.</p>".to_string() } else { format!("<ul>{rows}</ul>") };
            (title, format!("<h1>{}</h1>{rows}", escape_html(title)))
        }
    };
    page_shell(title, &format!("{}{body}", field_form("archive_find", "Find an article", find, "The start of its title", "Find")))
}

pub fn pack(file: &str, verified: &VerifiedPack) -> String {
    let about = &verified.pack.manifest;
    let pages: String = verified
        .pack
        .docs
        .iter()
        .take(200)
        .map(|d| format!("<li>{}<br><span class=\"quiet\">{}</span></li>", escape_html(&d.title), escape_html(&d.url)))
        .collect();
    page_shell(
        "Topic pack",
        &format!(
            r#"<h1>{name}</h1><p>{pages_in}, made {made}.</p>
<dl><dt>Signature</dt><dd><code>{fingerprint}</code></dd></dl>
<p>The pack has not been changed since it was signed. That does not say who signed it, so ask the person who gave it to you to read their signature aloud and compare.</p>
<div class="actions">{add}</div><ul>{pages}</ul>"#,
            name = escape_html(&about.name),
            pages_in = count(verified.pack.docs.len(), "page", "pages"),
            made = date(about.created),
            fingerprint = escape_html(&verified.fingerprint),
            add = button(&format!("pack_add:{file}"), "Add to my library"),
        ),
    )
}

pub fn unreadable(reason: &str) -> String {
    page_shell(
        "Cannot be read",
        &format!(
            r#"<h1>That file cannot be read</h1><p>{}</p><div class="actions"><button class="primary" data-send="back">Go back</button></div>"#,
            escape_html(reason)
        ),
    )
}
