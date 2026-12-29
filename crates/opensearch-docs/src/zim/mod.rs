//! Reader for openZIM archives (Kiwix), seeking to what it needs. Both the old
//! (`A`, `I`, ...) and new (`C`) namespace schemes are understood.

mod cluster;
mod dirent;
mod titles;

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::DocsError;
use cluster::Cluster;
use dirent::{Dirent, Target};
use titles::Titles;

const MAGIC: u32 = 0x044D_495A;
const HEADER_LEN: usize = 80;
const MAX_REDIRECTS: usize = 16;
const MAX_MIME_TYPES: usize = 4096;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ZimMetadata {
    pub title: String,
    pub language: String,
    pub article_count: u32,
}

/// One item's content. Redirects have already been followed.
#[derive(Debug, Clone, Default)]
pub struct ZimEntry {
    /// Without the namespace.
    pub path: String,
    pub title: String,
    pub mime: String,
    pub data: Vec<u8>,
}

/// A title search hit; pass `path` to [`Zim::get`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZimRef {
    pub path: String,
    pub title: String,
}

struct Header {
    new_scheme: bool,
    entry_count: u32,
    cluster_count: u32,
    path_ptr_pos: u64,
    title_ptr_pos: u64,
    cluster_ptr_pos: u64,
    mime_list_pos: u64,
    main_page: u32,
}

impl Header {
    fn parse(raw: &[u8; HEADER_LEN], file_len: u64) -> Result<Self, DocsError> {
        let u16_at = |at: usize| u16::from_le_bytes([raw[at], raw[at + 1]]);
        let u32_at = |at: usize| u32::from_le_bytes(std::array::from_fn(|i| raw[at + i]));
        let u64_at = |at: usize| u64::from_le_bytes(std::array::from_fn(|i| raw[at + i]));
        let (magic, major, minor) = (u32_at(0), u16_at(4), u16_at(6));
        if magic != MAGIC || !(5..=6).contains(&major) {
            return Err(DocsError::Malformed("not a supported ZIM archive".into()));
        }
        let header = Header {
            new_scheme: major == 6 && minor >= 1,
            entry_count: u32_at(24),
            cluster_count: u32_at(28),
            path_ptr_pos: u64_at(32),
            title_ptr_pos: u64_at(40),
            cluster_ptr_pos: u64_at(48),
            mime_list_pos: u64_at(56),
            main_page: u32_at(64),
        };
        let fits = |pos: u64, count: u32| {
            pos.checked_add(u64::from(count) * 8)
                .is_some_and(|end| end <= file_len)
        };
        if !fits(header.path_ptr_pos, header.entry_count)
            || !fits(header.cluster_ptr_pos, header.cluster_count)
        {
            return Err(DocsError::Malformed("ZIM archive is truncated".into()));
        }
        Ok(header)
    }
}

pub struct Zim {
    file: File,
    len: u64,
    header: Header,
    mime_types: Vec<String>,
    titles: Option<Titles>,
    cluster: Option<Cluster>,
}

impl Zim {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DocsError> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut raw = [0u8; HEADER_LEN];
        file.read_exact(&mut raw)
            .map_err(|_| DocsError::Malformed("not a ZIM archive".into()))?;
        let header = Header::parse(&raw, len)?;
        let mime_types = read_mime_types(&mut file, header.mime_list_pos)?;
        Ok(Self {
            file,
            len,
            header,
            mime_types,
            titles: None,
            cluster: None,
        })
    }

    pub fn metadata(&mut self) -> Result<ZimMetadata, DocsError> {
        Ok(ZimMetadata {
            title: self.metadata_value("Title")?,
            language: self.metadata_value("Language")?,
            article_count: self.article_count()?,
        })
    }

    fn metadata_value(&mut self, name: &str) -> Result<String, DocsError> {
        let Some(index) = self.find(b'M', name)? else {
            return Ok(String::new());
        };
        Ok(String::from_utf8_lossy(&self.entry(index)?.data)
            .trim()
            .to_string())
    }

    /// Front articles if the archive lists them, else the `text/html` counter.
    fn article_count(&mut self) -> Result<u32, DocsError> {
        if let Some(count) = self.titles()?.front_article_count() {
            return Ok(count);
        }
        let counter = self.metadata_value("Counter")?;
        let html = counter
            .split(';')
            .find_map(|p| p.strip_prefix("text/html=")?.parse().ok());
        match html {
            Some(count) => Ok(count),
            None => {
                let namespace = self.article_namespace();
                Ok(self.lower_bound(namespace + 1, "")? - self.lower_bound(namespace, "")?)
            }
        }
    }

    /// Looks up a path as written in the archive's links. A leading namespace
    /// such as `I/` is also accepted. `None` when there is no such item.
    pub fn get(&mut self, path: &str) -> Result<Option<ZimEntry>, DocsError> {
        let namespaces: &[u8] = if self.header.new_scheme { b"C" } else { b"AI-" };
        for &namespace in namespaces {
            if let Some(index) = self.find(namespace, path)? {
                return self.entry(index).map(Some);
            }
        }
        match path.as_bytes() {
            [namespace, b'/', ..] => match self.find(*namespace, &path[2..])? {
                Some(index) => self.entry(index).map(Some),
                None => Ok(None),
            },
            _ => Ok(None),
        }
    }

    pub fn main_page(&mut self) -> Result<Option<ZimEntry>, DocsError> {
        match self.header.main_page {
            u32::MAX => Ok(None),
            index => self.entry(index).map(Some),
        }
    }

    /// Articles whose title starts with `prefix`, also trying it capitalized
    /// and lower-cased, sorted by title.
    pub fn search_titles(&mut self, prefix: &str, limit: usize) -> Result<Vec<ZimRef>, DocsError> {
        let mut chars = prefix.chars();
        let capitalized: String = chars
            .next()
            .into_iter()
            .flat_map(char::to_uppercase)
            .chain(chars)
            .collect();
        let mut variants = vec![prefix.to_string(), capitalized, prefix.to_lowercase()];
        variants.sort();
        variants.dedup();
        let mut hits = Vec::new();
        for variant in variants {
            self.titles_starting_with(&variant, limit, &mut hits)?;
        }
        hits.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.path.cmp(&b.path)));
        hits.dedup();
        hits.truncate(limit);
        Ok(hits)
    }

    fn titles_starting_with(
        &mut self,
        prefix: &str,
        limit: usize,
        hits: &mut Vec<ZimRef>,
    ) -> Result<(), DocsError> {
        let namespace = self.article_namespace();
        let count = self.titles()?.len();
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = low + (high - low) / 2;
            let entry = self.title_entry(middle)?;
            if (entry.namespace, entry.title()) < (namespace, prefix) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        for position in (low..count).take(limit) {
            let entry = self.title_entry(position)?;
            if entry.namespace != namespace || !entry.title().starts_with(prefix) {
                break;
            }
            hits.push(ZimRef {
                title: entry.title().to_string(),
                path: entry.path,
            });
        }
        Ok(())
    }

    /// Every HTML article once (redirects skipped), in cluster order so that
    /// each cluster is decompressed only once.
    pub fn articles(
        &mut self,
    ) -> Result<impl Iterator<Item = Result<ZimEntry, DocsError>> + '_, DocsError> {
        let namespace = self.article_namespace();
        let range = self.lower_bound(namespace, "")?..self.lower_bound(namespace + 1, "")?;
        let mut order = Vec::new();
        for index in range {
            if let Target::Blob {
                mime,
                cluster,
                blob,
            } = self.dirent(index)?.target
            {
                if self
                    .mime_types
                    .get(usize::from(mime))
                    .is_some_and(|m| m.starts_with("text/html"))
                {
                    order.push((cluster, blob, index));
                }
            }
        }
        order.sort_unstable();
        Ok(order.into_iter().map(move |(.., index)| self.entry(index)))
    }

    fn article_namespace(&self) -> u8 {
        if self.header.new_scheme {
            b'C'
        } else {
            b'A'
        }
    }

    fn u64_at(&mut self, position: u64) -> Result<u64, DocsError> {
        let mut raw = [0; 8];
        self.file.seek(SeekFrom::Start(position))?;
        self.file.read_exact(&mut raw)?;
        Ok(u64::from_le_bytes(raw))
    }

    fn dirent(&mut self, index: u32) -> Result<Dirent, DocsError> {
        if index >= self.header.entry_count {
            return Err(DocsError::Malformed("entry index out of range".into()));
        }
        let position = self.u64_at(self.header.path_ptr_pos + u64::from(index) * 8)?;
        self.file.seek(SeekFrom::Start(position))?;
        Dirent::read(&mut BufReader::with_capacity(256, &mut self.file))
    }

    /// The first entry, in path order, not before `(namespace, path)`.
    fn lower_bound(&mut self, namespace: u8, path: &str) -> Result<u32, DocsError> {
        let (mut low, mut high) = (0, self.header.entry_count);
        while low < high {
            let middle = low + (high - low) / 2;
            let entry = self.dirent(middle)?;
            if (entry.namespace, entry.path.as_str()) < (namespace, path) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Ok(low)
    }

    fn find(&mut self, namespace: u8, path: &str) -> Result<Option<u32>, DocsError> {
        let index = self.lower_bound(namespace, path)?;
        if index >= self.header.entry_count {
            return Ok(None);
        }
        let entry = self.dirent(index)?;
        Ok((entry.namespace == namespace && entry.path == path).then_some(index))
    }

    fn entry(&mut self, mut index: u32) -> Result<ZimEntry, DocsError> {
        for _ in 0..=MAX_REDIRECTS {
            let dirent = self.dirent(index)?;
            match dirent.target {
                Target::Redirect(next) => index = next,
                Target::Missing => return Err(DocsError::NotFound),
                Target::Blob {
                    mime,
                    cluster,
                    blob,
                } => {
                    let mime = self.mime_types.get(usize::from(mime));
                    let mime = mime
                        .ok_or_else(|| DocsError::Malformed("unknown MIME type".into()))?
                        .clone();
                    let title = dirent.title().to_string();
                    let data = self.blob(cluster, blob)?;
                    return Ok(ZimEntry {
                        path: dirent.path,
                        title,
                        mime,
                        data,
                    });
                }
            }
        }
        Err(DocsError::Malformed("redirect loop".into()))
    }
}

fn read_mime_types(file: &mut File, position: u64) -> Result<Vec<String>, DocsError> {
    file.seek(SeekFrom::Start(position))?;
    let mut reader = BufReader::new(file);
    let mut types = Vec::new();
    loop {
        let mut raw = Vec::new();
        (&mut reader).take(256).read_until(0, &mut raw)?;
        if raw.pop() != Some(0) || types.len() >= MAX_MIME_TYPES {
            return Err(DocsError::Malformed("bad MIME type list".into()));
        }
        if raw.is_empty() {
            return Ok(types);
        }
        types.push(String::from_utf8_lossy(&raw).into_owned());
    }
}
