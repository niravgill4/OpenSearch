//! Reading without a connection: saved websites, trips, Wikipedia archives and topic packs.

use std::path::PathBuf;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use opensearch_crawler::{AsyncCrawler, ContentDeduplicator, CrawlConfig};
use opensearch_docs::offline::OfflineSite;
use opensearch_docs::packs::{generate_signing_key, read_verified, write_signed, Manifest, Pack, PackDoc, PackKey};
use opensearch_docs::reader::{sanitize_html, ImagePolicy};
use opensearch_docs::zim::Zim;
use opensearch_index::DocumentInput;
use opensearch_net::{FingerprintShield, IsolationPartition};

use super::{clean_path, Form};
use crate::app::{now, Job, OpenSearchApp};
use crate::pages::offline::{self, ArchiveView};
use crate::search_page::count;
use crate::tabs::{host_of, is_web_url, search_url, understand, Typed};
use crate::web_results::parse_ddg_html;

const SITE_PAGES: usize = 60;
const TRIP_PAGES: usize = 10;
/// Links inside an archive are made absolute under this address, which can never be a website.
const ARCHIVE: &str = "https://archive.invalid/";
const SAVED: &str = "opensearch-offline:";

impl OpenSearchApp {
    pub(super) fn offline_command(&mut self, name: &str, value: &str) -> bool {
        let id = self.tab().id;
        match name {
            "offline_save" => self.save_site(value),
            "offline_delete" => {
                if let Some(at) = value.parse().ok().filter(|at| *at < self.private.offline_sites.len()) {
                    self.private.offline_sites.remove(at);
                    self.changed();
                    self.open("opensearch://offline");
                }
            }
            "trip" => {
                let form = Form::read(value);
                self.pack_for_trip(form.text("topic"), form.text("map"));
            }
            "archive_add" => {
                let file = clean_path(value);
                match Zim::open(&file).and_then(|mut zim| zim.metadata()) {
                    Ok(about) => {
                        if !self.private.archives.contains(&file) {
                            self.private.archives.push(file);
                            self.changed();
                        }
                        self.redraw_own_pages();
                        self.tell(id, format!("Added {} with {}.", about.title, count(about.article_count as usize, "article", "articles")));
                    }
                    Err(e) => self.tell(id, format!("That is not an archive that can be read: {e}")),
                }
            }
            "archive_remove" => {
                if let Some(at) = value.parse().ok().filter(|at| *at < self.private.archives.len()) {
                    self.private.archives.remove(at);
                    self.changed();
                    self.redraw_own_pages();
                }
            }
            "archive_find" => {
                let file = self.page_argument("file").unwrap_or_default();
                self.open_page("archive", &[("file", &file), ("find", value)]);
            }
            "pack_make" => self.make_pack(value),
            "pack_open" => self.open_page("pack", &[("file", &clean_path(value).display().to_string())]),
            "pack_add" => self.add_pack(clean_path(value)),
            _ => return false,
        }
        true
    }

    /// Links on saved pages and in archives, which mean something only there.
    pub(crate) fn open_saved_link(&mut self, url: &str) -> bool {
        if url.starts_with(SAVED) {
            let site = self.page_argument("site").unwrap_or_default();
            let page = site.parse().ok().and_then(|n: usize| self.private.offline_sites.get(n));
            if let Some(url) = page.and_then(|s| s.link_target(url)).map(|p| p.url.clone()) {
                self.open_page("saved", &[("site", &site), ("page", &url)]);
            }
            return true;
        }
        if let Some(path) = url.strip_prefix(ARCHIVE) {
            let path = path.split(['#', '?']).next().unwrap_or_default();
            let path = percent_encoding::percent_decode_str(path).decode_utf8_lossy().into_owned();
            let file = self.page_argument("file").unwrap_or_default();
            self.open_page("archive", &[("file", &file), ("path", &path)]);
            return true;
        }
        false
    }

    pub(super) fn offline_page(&self, name: &str) -> Option<String> {
        let notice = self.tab().notice.as_deref();
        Some(match name {
            "offline" => {
                let archives: Vec<(String, String)> = self
                    .private
                    .archives
                    .iter()
                    .map(|file| {
                        let title = Zim::open(file).and_then(|mut zim| zim.metadata()).map(|about| about.title);
                        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        (file.display().to_string(), title.ok().filter(|t| !t.is_empty()).unwrap_or(name))
                    })
                    .collect();
                offline::offline(
                    &self.private.offline_sites,
                    &self.private.maps,
                    &archives,
                    self.last_website().as_deref().unwrap_or_default(),
                    self.vault.is_some(),
                    now(),
                    notice,
                )
            }
            "saved" => {
                let number: usize = self.page_argument("site")?.parse().ok()?;
                let site = self.private.offline_sites.get(number)?;
                match self.page_argument("page") {
                    Some(url) => offline::saved_page(number, site, site.lookup(&url)?, &site.render(&url)?),
                    None => offline::saved_site(number, site, now()),
                }
            }
            "archive" => {
                let file = self.page_argument("file")?;
                // Only archives the user added can be read through a page address.
                if !self.private.archives.iter().any(|a| a.display().to_string() == file) {
                    return None;
                }
                let find = self.page_argument("find").unwrap_or_default();
                match read_archive(&file, &find, self.page_argument("path").as_deref()) {
                    Ok(view) => offline::archive(&file, &find, &view),
                    Err(e) => offline::unreadable(&e.to_string()),
                }
            }
            "pack" => {
                let file = self.page_argument("file")?;
                match std::fs::read(&file).map_err(|e| e.to_string()).and_then(|b| read_verified(&b).map_err(|e| e.to_string())) {
                    Ok(pack) => offline::pack(&file, &pack),
                    Err(e) => offline::unreadable(&e),
                }
            }
            _ => return None,
        })
    }

    fn save_site(&mut self, typed: &str) {
        let tab = self.tab().id;
        let Some(Typed::Address(seed)) = understand(typed).filter(|t| matches!(t, Typed::Address(a) if is_web_url(a))) else {
            return self.tell(tab, "That is not a website address.");
        };
        let client = match self.client(self.tab().route, &format!("offline-{tab}")) {
            Ok(client) => client,
            Err(e) => return self.tell(tab, e),
        };
        let crawler = AsyncCrawler::with_fetcher(
            client,
            CrawlConfig {
                max_pages: SITE_PAGES,
                max_depth: 2,
                default_delay: Duration::from_millis(200),
                request_timeout: Duration::from_secs(20),
                user_agent: FingerprintShield::STANDARD_USER_AGENT.to_string(),
                respect_robots: true,
                same_host: true,
            },
        );
        let host = host_of(&seed).unwrap_or_default();
        self.tell(tab, format!("Saving {host}…"));
        let (report, epoch) = (self.reporter(), self.vault_epoch);
        self.spawn(async move {
            let progress = |done: usize| {
                let words = format!("Saving {host}: {} so far…", count(done, "page", "pages"));
                report(Box::new(move |app: &mut OpenSearchApp| app.tell(tab, words)));
            };
            let pages = crawler.collect(&[&seed], &mut ContentDeduplicator::new(0), progress).await;
            let title = pages.first().map_or_else(|| host.clone(), |p| p.document.title.clone());
            let mut site = OfflineSite::new(&seed, &title, now());
            for page in &pages {
                site.add_page(&page.document.url, &page.html);
            }
            Box::new(move |app: &mut OpenSearchApp| {
                app.site_saved(tab, epoch, site, &format!("Nothing could be read from {host}. It may be down, or it may not allow this."))
            }) as Job
        });
    }

    fn site_saved(&mut self, tab: u64, epoch: u64, site: OfflineSite, nothing: &str) {
        if epoch != self.vault_epoch {
            return;
        }
        if site.pages.is_empty() {
            return self.tell(tab, nothing);
        }
        let message = format!("Saved {} to read offline.", count(site.pages.len(), "page", "pages"));
        self.private.offline_sites.retain(|s| s.root_url != site.root_url);
        self.private.offline_sites.push(site);
        self.changed();
        self.redraw_own_pages();
        self.tell(tab, message);
    }

    /// Searches the web and saves the pages it finds.
    fn pack_for_trip(&mut self, topic: &str, map: &str) {
        let (tab, topic, map) = (self.tab().id, topic.trim().to_string(), map.to_string());
        if topic.is_empty() {
            return self.tell(tab, "Say where you are going, or what about.");
        }
        let client = match self.client(self.tab().route, &format!("trip-{tab}")) {
            Ok(client) => client,
            Err(e) => return self.tell(tab, e),
        };
        self.tell(tab, format!("Looking for pages about {topic}…"));
        let (report, epoch) = (self.reporter(), self.vault_epoch);
        self.spawn(async move {
            let words: String = url::form_urlencoded::byte_serialize(topic.as_bytes()).collect();
            let search = format!("https://html.duckduckgo.com/html/?q={words}");
            let get = |url: String| {
                let client = client.clone();
                async move { client.fetch_shielded(&url, &IsolationPartition::new(&url, "trip")).await }
            };
            let found = get(search).await.map(|page| parse_ddg_html(&page.body).0).unwrap_or_default();
            // The address names the trip, so that packing for it again replaces it.
            let mut trip = OfflineSite::new(&search_url(&topic), &topic, now());
            for hit in found.into_iter().take(TRIP_PAGES * 2) {
                if trip.pages.len() == TRIP_PAGES {
                    break;
                }
                if let Ok(page) = get(hit.url.clone()).await {
                    if page.status == 200 {
                        trip.add_page(&hit.url, &page.body);
                        trip.pages.retain(|p| p.text.len() > 200);
                    }
                }
                let words = format!("Packing {topic}: {} so far…", count(trip.pages.len(), "page", "pages"));
                report(Box::new(move |app: &mut OpenSearchApp| app.tell(tab, words)));
            }
            Box::new(move |app: &mut OpenSearchApp| {
                app.site_saved(tab, epoch, trip, "No pages could be saved. The search site may have refused, which often passes in a few minutes.");
                if epoch == app.vault_epoch && !map.is_empty() {
                    app.map_for_trip(tab, &topic, &map);
                }
            }) as Job
        });
    }

    fn make_pack(&mut self, project: &str) {
        let id = self.tab().id;
        let Some(project) = self.private.projects.iter().find(|p| p.name == project).cloned() else {
            return;
        };
        let library = self.library.read().unwrap_or_else(PoisonError::into_inner);
        let docs: Vec<PackDoc> = project
            .pages
            .iter()
            .filter_map(|(url, title)| {
                let text = library.text(url)?.to_string();
                Some(PackDoc { url: url.clone(), title: title.clone(), headings: Vec::new(), text })
            })
            .collect();
        drop(library);
        let missing = project.pages.len() - docs.len();
        if docs.is_empty() {
            return self.tell(id, "Save this project's pages to your library first. A pack is made from their saved text.");
        }
        let key: PackKey = self.private.pack_key.get_or_insert_with(generate_signing_key).clone();
        let pack = Pack {
            manifest: Manifest { name: project.name.clone(), topic: project.name.clone(), created: now(), ..Manifest::default() },
            docs,
        };
        self.changed();
        match write_signed(&pack, &key) {
            Ok(bytes) => {
                self.save_download(&format!("{}.ospack", safe_name(&project.name)), &bytes);
                if missing > 0 {
                    let words = format!(" {} not in your library and left out.", count(missing, "page is", "pages are"));
                    let said = format!("{}.{words}", self.status);
                    self.tell(id, said);
                }
            }
            Err(e) => self.tell(id, format!("The pack could not be made: {e}")),
        }
    }

    fn add_pack(&mut self, file: PathBuf) {
        let (tab, epoch) = (self.tab().id, self.vault_epoch);
        let library = Arc::clone(&self.library);
        self.spawn_blocking(move || {
            let read = std::fs::read(&file).map_err(|e| e.to_string()).and_then(|b| read_verified(&b).map_err(|e| e.to_string()));
            let message = match read {
                Ok(verified) => {
                    let documents: Vec<DocumentInput> = verified
                        .pack
                        .docs
                        .into_iter()
                        .filter(|d| is_web_url(&d.url))
                        .map(|d| DocumentInput {
                            domain: host_of(&d.url).unwrap_or_default(),
                            url: d.url,
                            title: d.title,
                            headings: d.headings.join(" "),
                            anchor_text: String::new(),
                            body: d.text,
                            filetype: "pack".to_string(),
                            timestamp_unix: now(),
                        })
                        .collect();
                    let added = documents.len();
                    crate::saving::add_in_batches(&library, documents);
                    format!("Added {} to your library.", count(added, "page", "pages"))
                }
                Err(e) => format!("The pack could not be added: {e}"),
            };
            Box::new(move |app| app.documents_added(tab, epoch, message))
        });
    }
}

fn read_archive(file: &str, find: &str, path: Option<&str>) -> Result<ArchiveView, opensearch_docs::DocsError> {
    let mut zim = Zim::open(file)?;
    let title = zim.metadata()?.title;
    if !find.is_empty() {
        return Ok(ArchiveView::Found { title, hits: zim.search_titles(find, 50)? });
    }
    let entry = match path {
        Some(path) => zim.get(path)?,
        None => zim.main_page()?,
    };
    Ok(match entry.filter(|e| e.mime.starts_with("text/")) {
        Some(entry) => {
            let base = format!("{ARCHIVE}{}", entry.path);
            let html = sanitize_html(&base, &String::from_utf8_lossy(&entry.data), ImagePolicy::Omit);
            ArchiveView::Article { title, heading: entry.title, html }
        }
        None => ArchiveView::Found { title, hits: Vec::new() },
    })
}

/// `name` without the characters Windows does not allow in file names.
pub(crate) fn safe_name(name: &str) -> String {
    let safe: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
    let safe = safe.trim().trim_end_matches('.').to_string();
    if safe.is_empty() { "OpenSearch".to_string() } else { safe }
}

#[cfg(test)]
mod tests {
    #[test]
    fn file_names_are_allowed_everywhere() {
        assert_eq!(super::safe_name("Porto: what/where?"), "Porto  what where");
        assert_eq!(super::safe_name("..."), "OpenSearch");
    }
}
