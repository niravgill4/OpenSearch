//! Bringing things over from another browser.

use opensearch_identity::import::BrowserProfile;

use super::{file_form, note, small_button};
use crate::search_page::{escape_html, page_shell};

pub fn import(profiles: &[BrowserProfile], vault_open: bool, notice: Option<&str>) -> String {
    let rows: String = profiles
        .iter()
        .enumerate()
        .map(|(n, p)| {
            let bookmarks = p.bookmarks.as_ref().map(|_| small_button(&format!("import_bookmarks:{n}"), "Bring bookmarks"));
            let history = p.history.as_ref().map(|_| small_button(&format!("import_history:{n}"), "Bring history"));
            format!(
                "<tr><td>{:?}</td><td>{}</td><td>{} {}</td></tr>",
                p.browser,
                escape_html(&p.name),
                bookmarks.unwrap_or_default(),
                history.unwrap_or_default()
            )
        })
        .collect();
    let found = if rows.is_empty() {
        "<p>No other browser was found on this computer.</p>".to_string()
    } else {
        format!("<table><thead><tr><th>Browser</th><th>Profile</th><th></th></tr></thead><tbody>{rows}</tbody></table>")
    };
    let vault = if vault_open {
        ""
    } else {
        r#"<p class="note">Passwords need your vault to be open. <button class="link" data-send="open_vault">Open your vault</button></p>"#
    };
    page_shell(
        "Import",
        &format!(
            r#"<h1>Bring your things over</h1>{note}{found}
<h2>Passwords</h2>
<p>Browsers lock their saved passwords, so export them first. In Chrome, Edge or Brave open Settings, then Passwords, then Export. In Firefox open Passwords, then the menu, then Export. Then choose the file here.</p>{vault}
<h2>From a file</h2>
{file}
<p class="quiet">This can be a passwords export (CSV) from a browser, Bitwarden or 1Password, or a bookmarks file (HTML) from any browser.</p>"#,
            note = note(notice),
            file = file_form("import_file", "The file’s location", "Import"),
        ),
    )
}
