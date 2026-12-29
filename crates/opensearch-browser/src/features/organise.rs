//! Bookmarks and projects.

use opensearch_identity::bookmarks::Bookmark;

use super::Form;
use crate::app::{now, OpenSearchApp};
use crate::pages::organise;
use crate::private_data::Project;

impl OpenSearchApp {
    pub(super) fn organise_command(&mut self, name: &str, value: &str) -> bool {
        let id = self.tab().id;
        match name {
            "bookmark" => self.toggle_bookmark(),
            "bookmark_remove" => {
                self.private.bookmarks.remove(value);
                self.changed();
                self.redraw_own_pages();
            }
            "bookmarks_find" => self.open_page("bookmarks", &[("find", value)]),
            "bookmarks_save" => {
                let file = self.private.bookmarks.export_netscape();
                self.save_download("OpenSearch bookmarks.html", file.as_bytes());
            }
            "project_new" => {
                let name = value.trim();
                if self.private.projects.iter().any(|p| p.name == name) {
                    self.tell(id, "There is already a project with that name.");
                } else if !name.is_empty() {
                    self.private.projects.push(Project { name: name.to_string(), ..Project::default() });
                    self.changed();
                    self.open_page("project", &[("name", name)]);
                }
            }
            "project_notes" => {
                let form = Form::read(value);
                let notes = form.text("notes").to_string();
                if let Some(project) = self.project_mut(form.text("name")) {
                    project.notes = notes;
                    self.changed();
                    self.tell(id, "Notes saved.");
                }
            }
            "project_add" => {
                let form = Form::read(value);
                let (address, title) = (form.text("url").to_string(), form.text("title").to_string());
                if let Some(project) = self.project_mut(form.text("name")) {
                    if !address.is_empty() && !project.pages.iter().any(|(url, _)| *url == address) {
                        project.pages.push((address, title));
                    }
                    self.changed();
                    self.redraw_own_pages();
                }
            }
            "project_drop" => {
                let form = Form::read(value);
                let address = form.text("url").to_string();
                if let Some(project) = self.project_mut(form.text("name")) {
                    project.pages.retain(|(url, _)| *url != address);
                    self.changed();
                    self.redraw_own_pages();
                }
            }
            "project_open" => {
                let pages = self.project_mut(value).map(|p| p.pages.clone()).unwrap_or_default();
                for (url, _) in pages {
                    self.command("new_tab");
                    self.open(&url);
                }
            }
            "project_delete" => {
                self.private.projects.retain(|p| p.name != value);
                self.changed();
                self.open("opensearch://projects");
            }
            _ => return false,
        }
        true
    }

    pub(super) fn organise_page(&self, name: &str) -> Option<String> {
        let notice = self.tab().notice.as_deref();
        Some(match name {
            "bookmarks" => {
                let find = self.page_argument("find").unwrap_or_default();
                let shown = if find.is_empty() {
                    self.private.bookmarks.bookmarks.iter().collect()
                } else {
                    self.private.bookmarks.search(&find)
                };
                organise::bookmarks(&shown, &find, notice)
            }
            "projects" => organise::projects(&self.private.projects, notice),
            "project" => {
                let name = self.page_argument("name")?;
                let project = self.private.projects.iter().find(|p| p.name == name)?;
                let open: Vec<(String, String)> = self
                    .tabs
                    .iter()
                    .filter(|t| t.is_website())
                    .map(|t| (t.url().to_string(), t.title().to_string()))
                    .filter(|(url, _)| !project.pages.iter().any(|(saved, _)| saved == url))
                    .collect();
                organise::project(project, &open, notice)
            }
            _ => return None,
        })
    }

    fn project_mut(&mut self, name: &str) -> Option<&mut Project> {
        self.private.projects.iter_mut().find(|p| p.name == name)
    }

    fn toggle_bookmark(&mut self) {
        let tab = self.tab();
        if !tab.is_website() {
            return;
        }
        let (url, title) = (tab.url().to_string(), tab.title().to_string());
        let saved = self.private.bookmarks.bookmarks.iter().find(|b| b.url == url).map(|b| b.id.clone());
        self.status = match saved {
            Some(id) => {
                self.private.bookmarks.remove(&id);
                "Bookmark removed.".to_string()
            }
            None => {
                let bookmark = Bookmark { url, title, added: now(), ..Bookmark::default() };
                match self.private.bookmarks.add(bookmark) {
                    Ok(_) => "Bookmark added.".to_string(),
                    Err(e) => format!("The bookmark could not be added: {e}"),
                }
            }
        };
        self.changed();
    }
}
