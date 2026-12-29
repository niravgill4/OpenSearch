//! Bookmarks and projects.

use opensearch_identity::bookmarks::Bookmark;

use super::{button, field_form, link, note, small_button};
use crate::private_data::Project;
use crate::search_page::{count, escape_html, page_shell};

pub fn bookmarks(list: &[&Bookmark], find: &str, notice: Option<&str>) -> String {
    let rows: String = list
        .iter()
        .map(|b| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
                link(&b.url, &b.title),
                escape_html(&b.folder.join(" / ")),
                small_button(&format!("bookmark_remove:{}", b.id), "Remove"),
            )
        })
        .collect();
    let body = if !rows.is_empty() {
        format!("<table><thead><tr><th>Page</th><th>Folder</th><th></th></tr></thead><tbody>{rows}</tbody></table>")
    } else if find.is_empty() {
        r#"<p>Press Ctrl+D on a page to bookmark it, or bring your bookmarks over from another browser.</p>
<div class="actions"><button data-send="go:opensearch://import">Import bookmarks</button></div>"#
            .to_string()
    } else {
        format!("<p>No bookmark matches “{}”.</p>", escape_html(find))
    };
    page_shell(
        "Bookmarks",
        &format!(
            "<h1>Bookmarks</h1>{}{}{body}<div class=\"actions\">{}</div>",
            note(notice),
            field_form("bookmarks_find", "Find a bookmark", find, "", "Find"),
            button("bookmarks_save", "Save a copy as a file"),
        ),
    )
}

fn project_address(name: &str) -> String {
    crate::features::own_address("project", &[("name", name)])
}

pub fn projects(list: &[Project], notice: Option<&str>) -> String {
    let rows: String = list
        .iter()
        .map(|p| {
            format!(
                "<li>{} <span class=\"quiet\">{}</span></li>",
                link(&project_address(&p.name), &p.name),
                count(p.pages.len(), "page", "pages")
            )
        })
        .collect();
    page_shell(
        "Projects",
        &format!(
            "<h1>Projects</h1><p>A project keeps pages and your notes on one subject together.</p>{}<ul>{rows}</ul>{}",
            note(notice),
            field_form("project_new", "New project", "", "Kitchen, thesis, trip to Porto", "Create"),
        ),
    )
}

pub fn project(project: &Project, open: &[(String, String)], notice: Option<&str>) -> String {
    let command = |name: &str, url: &str, title: &str| {
        let form = serde_json::json!({ "name": project.name, "url": url, "title": title });
        format!("{name}:{form}")
    };
    let rows: String = project
        .pages
        .iter()
        .map(|(url, title)| {
            format!("<li>{} {}</li>", link(url, title), small_button(&command("project_drop", url, ""), "Remove"))
        })
        .collect();
    let rows = if rows.is_empty() { "<p>No pages yet.</p>".to_string() } else { format!("<ul>{rows}</ul>") };
    let suggestions: String = open
        .iter()
        .map(|(url, title)| {
            format!("<li>{} {}</li>", escape_html(title), small_button(&command("project_add", url, title), "Add"))
        })
        .collect();
    let suggestions = if suggestions.is_empty() {
        String::new()
    } else {
        format!("<h3>Open in your tabs</h3><ul>{suggestions}</ul>")
    };
    let name = escape_html(&project.name);
    page_shell(
        &project.name,
        &format!(
            r#"<h1>{name}</h1>{note}
<h2>Pages</h2>{rows}
<div class="actions">{open_all}{pack}</div>
{suggestions}
<h2>Notes</h2>
<form data-send-all="project_notes:"><input type="hidden" name="name" value="{name}"><label for="notes">Your notes</label><textarea id="notes" name="notes" rows="10">{notes}</textarea><div class="actions"><button class="primary">Save notes</button></div></form>
<h2>Delete</h2>
<div class="actions"><button class="danger" data-send="project_delete:{name}" data-ask="Delete this project and its notes? The pages themselves stay in your library.">Delete project</button></div>"#,
            note = note(notice),
            open_all = button(&format!("project_open:{}", project.name), "Open all in tabs"),
            pack = button(&format!("pack_make:{}", project.name), "Make a topic pack to share"),
            notes = escape_html(&project.notes),
        ),
    )
}
