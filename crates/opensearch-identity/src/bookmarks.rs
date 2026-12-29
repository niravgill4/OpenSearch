//! The bookmark collection and its export to the Netscape HTML format.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::{Error, Result};

pub const MAX_BOOKMARKS: usize = 200_000;
pub const MAX_FOLDER_DEPTH: usize = 32;
const MAX_URL: usize = 8192;
const MAX_TITLE: usize = 2048;
const MAX_NAME: usize = 256;
const MAX_TAGS: usize = 32;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bookmark {
    pub id: String,
    pub url: String,
    pub title: String,
    /// Folder path from the top; empty means no folder.
    pub folder: Vec<String>,
    pub tags: Vec<String>,
    /// Unix seconds.
    pub added: u64,
}

impl Bookmark {
    /// Validates and normalizes. Script and data URLs are refused because opening
    /// one would run it in whatever page is showing.
    fn normalized(mut self) -> Result<Self> {
        if self.url.len() > MAX_URL {
            return Err(Error::TooLarge("bookmark address"));
        }
        let url = Url::parse(&self.url).map_err(|_| Error::Invalid("bookmark address"))?;
        if !matches!(url.scheme(), "http" | "https" | "ftp" | "file") {
            return Err(Error::Invalid("bookmark address"));
        }
        self.url = url.into();
        truncate(&mut self.title, MAX_TITLE);
        self.folder.truncate(MAX_FOLDER_DEPTH);
        self.folder.iter_mut().for_each(|f| truncate(f, MAX_NAME));
        self.tags.iter_mut().for_each(|t| {
            *t = t.replace(',', " ").trim().to_owned();
            truncate(t, MAX_NAME);
        });
        self.tags.retain(|t| !t.is_empty());
        self.tags.sort();
        self.tags.dedup();
        self.tags.truncate(MAX_TAGS);
        Ok(self)
    }
}

fn truncate(text: &mut String, max: usize) {
    if text.len() > max {
        let end = (0..=max).rev().find(|i| text.is_char_boundary(*i));
        text.truncate(end.unwrap_or(0));
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BookmarkStore {
    pub bookmarks: Vec<Bookmark>,
}

impl BookmarkStore {
    pub fn add(&mut self, bookmark: Bookmark) -> Result<String> {
        let mut bookmark = bookmark.normalized()?;
        if self.bookmarks.len() >= MAX_BOOKMARKS {
            return Err(Error::TooLarge("bookmark collection"));
        }
        bookmark.id = crate::random_id();
        let id = bookmark.id.clone();
        self.bookmarks.push(bookmark);
        Ok(id)
    }

    /// Replaces the bookmark with the same id (to rename, move or retag it).
    pub fn update(&mut self, bookmark: Bookmark) -> Result<()> {
        let bookmark = bookmark.normalized()?;
        let slot = self.bookmarks.iter_mut().find(|b| b.id == bookmark.id);
        *slot.ok_or(Error::NotFound)? = bookmark;
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|b| b.id != id);
        self.bookmarks.len() != before
    }

    /// Adds imported bookmarks, skipping unusable ones and any already present in
    /// the same folder. Returns how many were added.
    pub fn import(&mut self, bookmarks: Vec<Bookmark>) -> usize {
        let key = |b: &Bookmark| (b.url.clone(), b.folder.clone());
        let mut seen: HashSet<_> = self.bookmarks.iter().map(key).collect();
        let mut added = 0;
        for bookmark in bookmarks {
            let Ok(bookmark) = bookmark.normalized() else {
                continue;
            };
            if seen.insert(key(&bookmark)) && self.add(bookmark).is_ok() {
                added += 1;
            }
        }
        added
    }

    /// Every word of `query` must appear in the title, address, a tag or a folder.
    pub fn search(&self, query: &str) -> Vec<&Bookmark> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.bookmarks
            .iter()
            .filter(|b| {
                let mut text = format!("{}\n{}", b.title, b.url);
                for part in b.tags.iter().chain(&b.folder) {
                    text.push('\n');
                    text.push_str(part);
                }
                let text = text.to_lowercase();
                words.iter().all(|w| text.contains(w))
            })
            .collect()
    }

    pub fn in_folder(&self, folder: &[String]) -> Vec<&Bookmark> {
        self.bookmarks
            .iter()
            .filter(|b| b.folder == folder)
            .collect()
    }

    /// Every folder that holds a bookmark, parents included.
    pub fn folders(&self) -> Vec<Vec<String>> {
        let mut all = BTreeSet::new();
        for bookmark in &self.bookmarks {
            for depth in 1..=bookmark.folder.len() {
                all.insert(bookmark.folder[..depth].to_vec());
            }
        }
        all.into_iter().collect()
    }

    pub fn export_netscape(&self) -> String {
        let mut root = Folder::default();
        for bookmark in &self.bookmarks {
            let mut folder = &mut root;
            for name in bookmark.folder.iter().take(MAX_FOLDER_DEPTH) {
                folder = folder.folders.entry(name).or_default();
            }
            folder.items.push(bookmark);
        }
        let mut html = String::from(
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n\
<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n",
        );
        root.write(&mut html);
        html
    }
}

#[derive(Default)]
struct Folder<'a> {
    folders: BTreeMap<&'a str, Folder<'a>>,
    items: Vec<&'a Bookmark>,
}

impl Folder<'_> {
    fn write(&self, html: &mut String) {
        html.push_str("<DL><p>\n");
        for (name, folder) in &self.folders {
            html.push_str(&format!("<DT><H3>{}</H3>\n", escape(name)));
            folder.write(html);
        }
        for item in &self.items {
            let tags = item.tags.join(",");
            html.push_str(&format!(
                "<DT><A HREF=\"{}\" ADD_DATE=\"{}\" TAGS=\"{}\">{}</A>\n",
                escape(&item.url),
                item.added,
                escape(&tags),
                escape(&item.title)
            ));
        }
        html.push_str("</DL><p>\n");
    }
}

fn escape(text: &str) -> std::borrow::Cow<'_, str> {
    html_escape::encode_safe(text)
}
