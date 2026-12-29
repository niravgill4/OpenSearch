//! Add-ons, what each may do, and where to add one.

use std::sync::Arc;

use super::{button, file_form, note, switch};
use crate::features::Installed;
use crate::search_page::{escape_html, page_shell};

pub(crate) fn addons(installed: &[Arc<Installed>], on: &[String], notice: Option<&str>) -> String {
    let list: String = installed
        .iter()
        .map(|a| {
            let manifest = &a.addon.manifest;
            let may: String =
                manifest.permission_sentences().iter().map(|s| format!("<li>{}</li>", escape_html(s))).collect();
            format!(
                r#"<h2>{} <small class="quiet">{}</small></h2><p>{}</p><p>It may:</p><ul>{may}</ul>{}<div class="actions">{}</div>"#,
                escape_html(&manifest.name),
                escape_html(&manifest.version),
                escape_html(&manifest.description),
                switch(&format!("addon_on:{}", a.id), on.contains(&a.id), "Let it do this"),
                button(&format!("addon_remove:{}", a.id), "Remove"),
            )
        })
        .collect();
    let none = if installed.is_empty() { "<p>You have no add-ons.</p>" } else { "" };
    page_shell(
        "Add-ons",
        &format!(
            r#"<h1>Add-ons</h1>{}<p>An add-on can restyle websites, show notes about them or reorder search results. It runs in a sandbox, without the internet or your files, and does only what you allow.</p>{none}{list}<h2>Add one</h2>{}"#,
            note(notice),
            file_form("addon_add", "The add-on’s zip file", "Add"),
        ),
    )
}
